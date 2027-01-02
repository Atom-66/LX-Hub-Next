//! Single-instance lock, focus handover and update-restart coordination.
//!
//! Only one LX-Hub-Next process may own the HID++ device at a time: opening
//! `/dev/hidraw*` is exclusive, so a second instance would show an empty
//! "No mouse connected" window. A second launch therefore either waits for the
//! previous PID of an update restart to exit or forwards focus to the running
//! instance and exits without creating a window.
//!
//! Restart after an update is a two-step handoff:
//! 1. the old process launches the replacement binary with
//!    `--wait-for-pid <old_pid>`, so the replacement blocks in `main` before it
//!    touches the lock, the window or any device node;
//! 2. the old process then stops its worker/macro threads (releasing hidraw,
//!    uinput and PipeWire resources) and leaves its event loop normally.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Internal argv flag used by the update restart handoff.
pub const WAIT_FOR_PID_FLAG: &str = "--wait-for-pid";
/// Upper bound the replacement waits for the previous process to disappear.
pub const WAIT_FOR_PID_TIMEOUT: Duration = Duration::from_secs(10);

const LOCK_FILE: &str = "lxhub-gui.lock";
const SOCKET_FILE: &str = "lxhub-gui.sock";
const FOCUS_COMMAND: &str = "show";
const LISTENER_POLL_INTERVAL: Duration = Duration::from_millis(20);
const FOCUS_CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);

type FocusCallback = Arc<dyn Fn() + Send + Sync + 'static>;

/// Directory holding the single-instance lock and focus socket.
///
/// `LXHUB_INSTANCE_DIR` overrides everything (tests, isolated runs); otherwise
/// `$XDG_RUNTIME_DIR/lx-hub` (cleared at logout), then `$XDG_CONFIG_HOME/lx-hub`,
/// `$HOME/.config/lx-hub` and finally a per-user temp directory.
pub fn default_instance_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("LXHUB_INSTANCE_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    for (var, suffix) in [("XDG_RUNTIME_DIR", "lx-hub"), ("XDG_CONFIG_HOME", "lx-hub")] {
        if let Ok(base) = std::env::var(var) {
            let base = base.trim();
            if !base.is_empty() {
                return Path::new(base).join(suffix);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home = home.trim();
        if !home.is_empty() {
            return Path::new(home).join(".config").join("lx-hub");
        }
    }
    PathBuf::from(format!("/tmp/lx-hub-{}", unsafe { libc::geteuid() }))
}

struct ListenerShared {
    state: Mutex<ListenerState>,
    stop: AtomicBool,
}

#[derive(Default)]
struct ListenerState {
    handler: Option<FocusCallback>,
    pending: bool,
}

/// Ownership of the single-instance lock plus the focus-request socket.
///
/// The lock is a `flock(LOCK_EX)` on `lxhub-gui.lock`; the kernel releases it
/// when the process exits, even after a crash. The socket lets another launch
/// ask the running instance to show and focus its window.
pub struct InstanceGuard {
    lock_file: Option<File>,
    socket_path: PathBuf,
    shared: Arc<ListenerShared>,
    listener: Option<JoinHandle<()>>,
}

impl InstanceGuard {
    /// Tries to become the primary instance in `dir`.
    ///
    /// Returns `Ok(Some(guard))` when this process owns the lock,
    /// `Ok(None)` when another live process already holds it.
    pub fn try_acquire_in(dir: &Path) -> Result<Option<Self>, String> {
        fs::create_dir_all(dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        let lock_path = dir.join(LOCK_FILE);
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|err| format!("cannot open {}: {err}", lock_path.display()))?;
        if !try_lock_exclusive(&lock_file)? {
            return Ok(None);
        }
        // Record the owning PID for diagnostics only; the flock is the lock.
        let _ = lock_file.set_len(0);
        let mut file_ref = &lock_file;
        let _ = writeln!(file_ref, "{}", std::process::id());

        // We hold the exclusive lock, so a leftover socket cannot belong to a
        // live primary instance and is safe to replace.
        let socket_path = dir.join(SOCKET_FILE);
        let _ = fs::remove_file(&socket_path);
        let listener = match UnixListener::bind(&socket_path) {
            Ok(listener) => listener,
            Err(err) => {
                let _ = fs::remove_file(&socket_path);
                return Err(format!(
                    "cannot bind focus socket {}: {err}",
                    socket_path.display()
                ));
            }
        };
        if let Err(err) = listener.set_nonblocking(true) {
            let _ = fs::remove_file(&socket_path);
            return Err(format!(
                "cannot configure focus socket {}: {err}",
                socket_path.display()
            ));
        }
        let shared = Arc::new(ListenerShared {
            state: Mutex::new(ListenerState::default()),
            stop: AtomicBool::new(false),
        });
        let listener_shared = shared.clone();
        let listener_thread = match std::thread::Builder::new()
            .name("lxhub-instance".into())
            .spawn(move || run_listener(listener, listener_shared))
        {
            Ok(handle) => handle,
            Err(err) => {
                let _ = fs::remove_file(&socket_path);
                return Err(format!("cannot start instance listener: {err}"));
            }
        };
        Ok(Some(Self {
            lock_file: Some(lock_file),
            socket_path,
            shared,
            listener: Some(listener_thread),
        }))
    }

    /// Acquires the lock in [`default_instance_dir`].
    pub fn try_acquire_default() -> Result<Option<Self>, String> {
        Self::try_acquire_in(&default_instance_dir())
    }

    /// Registers the action that shows and focuses the main window. A focus
    /// request that arrived before registration is replayed immediately.
    pub fn set_focus_handler<F>(&self, handler: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        let handler: FocusCallback = Arc::new(handler);
        let pending = {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.handler = Some(handler.clone());
            std::mem::replace(&mut state.pending, false)
        };
        if pending {
            handler();
        }
    }

    #[cfg(test)]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    #[cfg(test)]
    fn has_pending_focus(&self) -> bool {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pending
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.listener.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket_path);
        if let Some(file) = self.lock_file.take() {
            unsafe {
                libc::flock(file.as_raw_fd(), libc::LOCK_UN);
            }
            drop(file);
        }
    }
}

fn run_listener(listener: UnixListener, shared: Arc<ListenerShared>) {
    while !shared.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0u8; 64];
                if let Ok(n) = stream.read(&mut buf)
                    && std::str::from_utf8(&buf[..n])
                        .map(|text| text.trim() == FOCUS_COMMAND)
                        .unwrap_or(false)
                {
                    dispatch_focus(&shared);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(LISTENER_POLL_INTERVAL);
            }
            Err(_) => std::thread::sleep(LISTENER_POLL_INTERVAL),
        }
    }
}

fn dispatch_focus(shared: &ListenerShared) {
    let handler = {
        let mut state = shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match state.handler.clone() {
            Some(handler) => {
                state.pending = false;
                Some(handler)
            }
            None => {
                state.pending = true;
                None
            }
        }
    };
    if let Some(handler) = handler {
        handler();
    }
}

fn try_lock_exclusive(file: &File) -> Result<bool, String> {
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        Ok(false)
    } else {
        Err(format!("flock failed: {err}"))
    }
}

/// Asks the primary instance in `dir` to show and focus its window.
///
/// Retries until `timeout` because the primary may still be binding its socket
/// during startup. Returns `true` when an instance accepted the request.
pub fn request_focus_in(dir: &Path, timeout: Duration) -> bool {
    let socket = dir.join(SOCKET_FILE);
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(mut stream) = UnixStream::connect(&socket) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            if stream
                .write_all(format!("{FOCUS_COMMAND}\n").as_bytes())
                .is_ok()
            {
                return true;
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Forwards focus to the primary instance in [`default_instance_dir`].
pub fn request_focus_default() -> bool {
    request_focus_in(&default_instance_dir(), FOCUS_CONNECT_TIMEOUT)
}

/// True when `pid` refers to a live (non-zombie) process.
pub fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc != 0 {
        let err = io::Error::last_os_error();
        // ESRCH: gone. EPERM: exists but owned by another user (PID reuse).
        if matches!(err.raw_os_error(), Some(libc::ESRCH) | Some(libc::EPERM)) {
            return false;
        }
    }
    // A zombie has already released its file descriptors (hidraw, lock) and is
    // only waiting to be reaped.
    if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some(index) = stat.rfind(')')
        && let Some(state) = stat[index + 1..].split_whitespace().next()
        && matches!(state, "Z" | "X" | "x")
    {
        return false;
    }
    true
}

/// Waits until `pid` has exited or `timeout` elapsed. Returns `true` if gone.
pub fn wait_for_pid_exit(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !pid_is_alive(pid) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Extracts `--wait-for-pid <pid>` / `--wait-for-pid=<pid>` from argv.
pub fn parse_wait_for_pid<I, S>(args: I) -> Option<u32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let text = arg.as_ref().to_string_lossy();
        if text == WAIT_FOR_PID_FLAG {
            return iter
                .next()
                .and_then(|value| value.as_ref().to_string_lossy().trim().parse::<u32>().ok());
        }
        if let Some(value) = text.strip_prefix("--wait-for-pid=") {
            return value.trim().parse::<u32>().ok();
        }
    }
    None
}

/// Builds the argv for the replacement process: drops any previous handover
/// flag and appends `--wait-for-pid <old_pid>`.
pub fn replacement_args<I, S>(args: I, old_pid: u32) -> Vec<OsString>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut out = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let arg = arg.as_ref().to_os_string();
        let text = arg.to_string_lossy();
        if text == WAIT_FOR_PID_FLAG {
            let _ = iter.next();
            continue;
        }
        if text.starts_with("--wait-for-pid=") {
            continue;
        }
        out.push(arg);
    }
    out.push(OsString::from(WAIT_FOR_PID_FLAG));
    out.push(OsString::from(old_pid.to_string()));
    out
}

/// Picks the binary to relaunch: the AppImage itself when running from one,
/// otherwise the starting executable with the Linux ` (deleted)` suffix removed
/// (the package update replaced it on disk while the old inode is still running).
pub fn resolve_restart_binary(appimage: Option<&str>, current_exe: &Path) -> PathBuf {
    if let Some(path) = appimage.map(str::trim).filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    let text = current_exe.to_string_lossy();
    if let Some(stripped) = text.strip_suffix(" (deleted)") {
        return PathBuf::from(stripped);
    }
    current_exe.to_path_buf()
}

/// Resolves the binary for an in-app restart from the running environment.
pub fn restart_binary() -> io::Result<PathBuf> {
    let current = std::env::current_exe()?;
    let appimage = std::env::var("APPIMAGE").ok();
    Ok(resolve_restart_binary(appimage.as_deref(), &current))
}

/// Spawns the replacement binary detached from any Rust handle.
pub fn spawn_replacement(binary: &Path, args: &[OsString]) -> io::Result<Child> {
    Command::new(binary).args(args).spawn()
}

/// Ordered restart handoff used by "Restart now".
///
/// Launches the replacement first (it waits in `main` for this PID via
/// `--wait-for-pid`), then runs `release` to stop worker/macro threads and
/// close every device handle. If the launch fails, `release` is not called and
/// the running instance keeps all of its resources.
pub fn perform_restart_handoff<C>(
    launch: impl FnOnce() -> io::Result<C>,
    release: impl FnOnce(),
) -> Result<C, String> {
    let child = launch().map_err(|err| format!("Failed to start the updated instance: {err}"))?;
    release();
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::sync::atomic::AtomicUsize;

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lxhub-instance-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct ExclusiveDevice {
        _file: File,
    }

    impl ExclusiveDevice {
        fn lock(path: &Path) -> Self {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
                .unwrap();
            assert!(try_lock_exclusive(&file).unwrap());
            Self { _file: file }
        }
    }

    #[test]
    fn instance_lock_is_exclusive_and_releases_on_drop() {
        let dir = temp_dir("lock");
        let primary = InstanceGuard::try_acquire_in(&dir)
            .unwrap()
            .expect("first instance owns the lock");
        assert!(dir.join(LOCK_FILE).exists());
        assert!(dir.join(SOCKET_FILE).exists());
        assert_eq!(
            fs::read_to_string(dir.join(LOCK_FILE)).unwrap().trim(),
            std::process::id().to_string()
        );

        let second = InstanceGuard::try_acquire_in(&dir).unwrap();
        assert!(second.is_none(), "a second instance must not take the lock");

        drop(primary);
        let third = InstanceGuard::try_acquire_in(&dir)
            .unwrap()
            .expect("lock is reusable after the primary exits");
        assert!(third.socket_path().exists());
        drop(third);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn focus_request_is_delivered_to_the_primary_instance() {
        let dir = temp_dir("focus");
        let primary = InstanceGuard::try_acquire_in(&dir).unwrap().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        primary.set_focus_handler(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });

        assert!(request_focus_in(&dir, Duration::from_millis(1500)));
        let deadline = Instant::now() + Duration::from_secs(2);
        while hits.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        drop(primary);
        assert!(
            !request_focus_in(&dir, Duration::from_millis(100)),
            "no primary instance should accept focus"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn focus_request_before_handler_registration_is_replayed() {
        let dir = temp_dir("focus-pending");
        let primary = InstanceGuard::try_acquire_in(&dir).unwrap().unwrap();
        assert!(request_focus_in(&dir, Duration::from_millis(1500)));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !primary.has_pending_focus() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(primary.has_pending_focus());

        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        primary.set_focus_handler(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        drop(primary);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wait_for_pid_exit_waits_for_child_and_detects_zombies() {
        assert!(!pid_is_alive(999_999_999));
        assert!(wait_for_pid_exit(999_999_999, Duration::from_millis(10)));

        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        assert!(pid_is_alive(pid));
        assert!(!wait_for_pid_exit(pid, Duration::from_millis(150)));

        let killer_pid = pid;
        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            unsafe {
                libc::kill(killer_pid as libc::pid_t, libc::SIGKILL);
            }
        });
        let started = Instant::now();
        assert!(wait_for_pid_exit(pid, Duration::from_secs(5)));
        assert!(started.elapsed() >= Duration::from_millis(120));
        killer.join().unwrap();
        // SIGKILL leaves a zombie until `wait`; it must already count as gone.
        assert!(!pid_is_alive(pid));
        let _ = child.wait();
    }

    #[test]
    fn replacement_args_append_wait_for_pid_and_drop_previous_handover_flag() {
        let args = [
            "--hidden",
            "--wait-for-pid",
            "99",
            "--foo=bar",
            "--wait-for-pid=55",
        ];
        let built = replacement_args(args, 4242);
        let texts: Vec<String> = built
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            texts,
            vec!["--hidden", "--foo=bar", "--wait-for-pid", "4242"]
        );
        assert_eq!(parse_wait_for_pid(built), Some(4242));
    }

    #[test]
    fn parse_wait_for_pid_accepts_space_and_equals_forms() {
        assert_eq!(parse_wait_for_pid(["--wait-for-pid", "123"]), Some(123));
        assert_eq!(parse_wait_for_pid(["--wait-for-pid=456"]), Some(456));
        assert_eq!(parse_wait_for_pid(["--wait-for-pid", "abc"]), None);
        assert_eq!(parse_wait_for_pid(["--hidden"]), None);
        assert_eq!(parse_wait_for_pid(Vec::<String>::new()), None);
    }

    #[test]
    fn restart_binary_prefers_appimage_and_strips_deleted_suffix() {
        assert_eq!(
            resolve_restart_binary(
                Some("/home/user/Apps/LX-Hub-Next.AppImage"),
                Path::new("/tmp/.mount_lxhub/usr/bin/lxhub-gui")
            ),
            PathBuf::from("/home/user/Apps/LX-Hub-Next.AppImage")
        );
        assert_eq!(
            resolve_restart_binary(None, Path::new("/usr/bin/lxhub-gui (deleted)")),
            PathBuf::from("/usr/bin/lxhub-gui")
        );
        assert_eq!(
            resolve_restart_binary(None, Path::new("/usr/bin/lxhub-gui")),
            PathBuf::from("/usr/bin/lxhub-gui")
        );
        assert_eq!(
            resolve_restart_binary(Some("   "), Path::new("/usr/bin/lxhub-gui")),
            PathBuf::from("/usr/bin/lxhub-gui")
        );
    }

    #[test]
    fn restart_handoff_spawns_replacement_before_releasing_exclusive_device() {
        let dir = temp_dir("handoff");
        let device_path = dir.join("fake-hidraw");
        let device = ExclusiveDevice::lock(&device_path);
        let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let launch_events = events.clone();
        let launch_device = device_path.clone();
        let release_events = events.clone();

        let result = perform_restart_handoff(
            move || {
                launch_events.lock().unwrap().push("launch");
                // The old instance is still alive at spawn time and holds the
                // exclusive hidraw handle, so the replacement cannot open it yet.
                let probe = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&launch_device)
                    .unwrap();
                assert!(
                    !try_lock_exclusive(&probe).unwrap(),
                    "the old instance must still own the device when the replacement is spawned"
                );
                Ok(())
            },
            move || {
                release_events.lock().unwrap().push("release");
                drop(device);
            },
        );

        assert!(result.is_ok());
        assert_eq!(*events.lock().unwrap(), vec!["launch", "release"]);
        // Once released (old worker stopped), the new instance can take over.
        let after = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&device_path)
            .unwrap();
        assert!(try_lock_exclusive(&after).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_handoff_keeps_old_resources_when_launch_fails() {
        let released = Arc::new(AtomicBool::new(false));
        let flag = released.clone();
        let result: Result<(), String> = perform_restart_handoff(
            || Err(io::Error::new(io::ErrorKind::NotFound, "missing binary")),
            move || {
                flag.store(true, Ordering::SeqCst);
            },
        );
        assert!(result.is_err());
        assert!(
            !released.load(Ordering::SeqCst),
            "a failed launch must not stop the running instance"
        );
    }

    #[test]
    fn spawn_replacement_runs_binary_and_reports_spawn_errors() {
        let mut child = spawn_replacement(
            Path::new("/bin/sh"),
            &[OsString::from("-c"), OsString::from("exit 0")],
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
        let err = spawn_replacement(Path::new("/nonexistent/lxhub-gui"), &[]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    /// Child-process probe used by the cross-process restart handover test.
    #[test]
    #[ignore = "spawned as a child process by restart_handover_waits_for_previous_pid_before_taking_device"]
    fn new_instance_probe() {
        let Ok(scratch) = std::env::var("LXHUB_INSTANCE_PROBE_DIR") else {
            return;
        };
        let scratch = PathBuf::from(scratch);
        let Some(old_pid) = std::env::var("LXHUB_INSTANCE_PROBE_OLD_PID")
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
        else {
            return;
        };
        fs::write(scratch.join("started"), std::process::id().to_string()).unwrap();
        let started = Instant::now();
        let waited = wait_for_pid_exit(old_pid, Duration::from_secs(10));
        let elapsed_ms = started.elapsed().as_millis();
        let dir = scratch.join("instance");
        let guard = InstanceGuard::try_acquire_in(&dir).unwrap();
        let acquired = guard.is_some();
        let device_free = OpenOptions::new()
            .read(true)
            .write(true)
            .open(scratch.join("device"))
            .ok()
            .and_then(|file| try_lock_exclusive(&file).ok())
            .unwrap_or(false);
        let report = format!(
            "waited={waited} elapsed_ms={elapsed_ms} acquired={acquired} device_free={device_free}"
        );
        fs::write(scratch.join("result"), report).unwrap();
        drop(guard);
    }

    #[test]
    fn restart_handover_waits_for_previous_pid_before_taking_device() {
        let scratch = temp_dir("handover-e2e");
        let device = scratch.join("device");
        fs::write(&device, b"hidraw").unwrap();
        let ready = scratch.join("ready");
        let script = format!(
            "exec 9>\"{}\"; flock -x 9; : > \"{}\"; exec sleep 30",
            device.display(),
            ready.display()
        );
        let mut old = Command::new("sh").arg("-c").arg(&script).spawn().unwrap();
        let old_pid = old.id();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !ready.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "old instance must hold the device lock");

        let test_exe = std::env::current_exe().unwrap();
        let mut probe = Command::new(&test_exe)
            .args([
                "--exact",
                "instance::tests::new_instance_probe",
                "--ignored",
                "--nocapture",
            ])
            .env("LXHUB_INSTANCE_PROBE_DIR", &scratch)
            .env("LXHUB_INSTANCE_PROBE_OLD_PID", old_pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        // Wait until the probe has entered its wait loop, then verify it keeps
        // waiting and does not touch the device while the old PID lives.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !scratch.join("started").exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            scratch.join("started").exists(),
            "replacement probe must start"
        );
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            probe.try_wait().unwrap().is_none(),
            "replacement must wait for the old PID to exit"
        );
        assert!(
            !scratch.join("result").exists(),
            "replacement must not probe the device before the old PID exits"
        );

        // Simulate the old instance exiting and releasing hidraw.
        unsafe {
            libc::kill(old_pid as libc::pid_t, libc::SIGTERM);
        }
        let _ = old.wait();

        let deadline = Instant::now() + Duration::from_secs(12);
        while !scratch.join("result").exists() && Instant::now() < deadline {
            if let Some(status) = probe.try_wait().unwrap()
                && !status.success()
            {
                panic!("replacement probe failed: {status}");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let report =
            fs::read_to_string(scratch.join("result")).expect("replacement must finish its probe");
        let _ = probe.wait();
        assert!(report.contains("waited=true"), "{report}");
        assert!(report.contains("acquired=true"), "{report}");
        assert!(report.contains("device_free=true"), "{report}");
        let elapsed_ms: u128 = report
            .split("elapsed_ms=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        assert!(
            elapsed_ms >= 250,
            "replacement must wait for the old PID exit, report: {report}"
        );
        let _ = fs::remove_dir_all(&scratch);
    }
}

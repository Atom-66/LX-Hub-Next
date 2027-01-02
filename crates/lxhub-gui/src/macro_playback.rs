//! Playback engine for saved macros.
//!
//! Compiles macro steps into timed Linux input events and executes them on a
//! dedicated thread with a cancellable per-trigger state machine. It implements
//! the four G HUB-style playback modes and injects events through `/dev/uinput`.
//!
//! Safety guarantees enforced by this engine:
//! - every tap/click step is executed as an explicit `DOWN -> hold -> UP`
//!   sequence, never leaving a button or key pressed down on its own;
//! - every pressed key/button is tracked per running macro and released with a
//!   matching `KEY_UP`/`BTN_UP` on stop, release, error, shutdown or kill-switch;
//! - repeating modes (`Repeat While Holding`, `Toggle`, `Sequence`) have a
//!   minimum interval between iterations and a hard iteration/duration cap.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lxhub_daemon::PlannedStep;
use lxhub_daemon::evdev::{EV_KEY, EV_SYN, InputEvent};
use lxhub_daemon::uinput::{MACRO_DEVICE_NAME, UinputDevice};

use crate::macros::{MacroDefinition, MacroMode, compile_steps, validate_definition};

/// How long a click/tap holds `DOWN` before emitting the matching `UP`.
pub const TAP_HOLD_MS: u16 = 15;
/// Minimum start-to-start interval between iterations of a repeating macro.
pub const MIN_REPEAT_INTERVAL_MS: u16 = 50;
/// Hard cap on loop iterations per activation of a repeating macro.
pub const MAX_REPEAT_ITERATIONS: u32 = 600;
/// Hard cap on continuous run time (seconds) of a repeating macro.
pub const MAX_REPEAT_DURATION_SECS: u64 = 60;

/// Safety limits applied to the playback thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackLimits {
    /// Minimum start-to-start interval between loop iterations.
    pub min_repeat_interval_ms: u16,
    /// Maximum loop iterations per activation.
    pub max_repeat_iterations: u32,
    /// Maximum continuous run time of a repeating macro.
    pub max_repeat_duration: Duration,
}

impl Default for PlaybackLimits {
    fn default() -> Self {
        Self {
            min_repeat_interval_ms: MIN_REPEAT_INTERVAL_MS,
            max_repeat_iterations: MAX_REPEAT_ITERATIONS,
            max_repeat_duration: Duration::from_secs(MAX_REPEAT_DURATION_SECS),
        }
    }
}

/// A macro compiled for every playback phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledMacro {
    pub id: String,
    pub name: String,
    pub mode: MacroMode,
    pub press: Vec<PlannedStep>,
    pub hold: Vec<PlannedStep>,
    pub release: Vec<PlannedStep>,
}

impl CompiledMacro {
    /// Validates and compiles a saved definition.
    pub fn compile(definition: &MacroDefinition) -> Result<Self, String> {
        validate_definition(definition)?;
        let (press, hold, release) = match definition.mode {
            MacroMode::Sequence => {
                let phases = definition.sequence_phases();
                (
                    split_tap_steps(compile_steps(&phases.on_press)?),
                    split_tap_steps(compile_steps(&phases.on_hold)?),
                    split_tap_steps(compile_steps(&phases.on_release)?),
                )
            }
            _ => (
                split_tap_steps(compile_steps(&definition.steps)?),
                Vec::new(),
                Vec::new(),
            ),
        };
        Ok(Self {
            id: definition.id.clone(),
            name: definition.name.clone(),
            mode: definition.mode,
            press,
            hold,
            release,
        })
    }

    /// Total events across all plans; useful for sanity checks in tests.
    #[cfg(test)]
    pub fn event_count(&self) -> usize {
        self.press
            .iter()
            .chain(self.hold.iter())
            .chain(self.release.iter())
            .map(|step| step.events.len())
            .sum()
    }
}

/// Rewrites click/tap steps into an explicit `DOWN -> hold -> UP` pair so the
/// button is never held down without its release event and there is a real
/// delay between press and release.
fn split_tap_steps(steps: Vec<PlannedStep>) -> Vec<PlannedStep> {
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        if let Some((press, release)) = split_click_step(&step) {
            out.push(press);
            out.push(release);
        } else {
            out.push(step);
        }
    }
    out
}

fn split_click_step(step: &PlannedStep) -> Option<(PlannedStep, PlannedStep)> {
    let events = &step.events;
    if events.len() == 4
        && events[0].ev_type == EV_KEY
        && events[0].value == 1
        && events[1].ev_type == EV_SYN
        && events[2].ev_type == EV_KEY
        && events[2].code == events[0].code
        && events[2].value == 0
        && events[3].ev_type == EV_SYN
    {
        Some((
            PlannedStep {
                events: events[..2].to_vec(),
                delay_ms: TAP_HOLD_MS,
            },
            PlannedStep {
                events: events[2..].to_vec(),
                delay_ms: step.delay_ms,
            },
        ))
    } else {
        None
    }
}

/// Tracks keys/buttons currently pressed down by one running macro so they can
/// always be released cleanly.
#[derive(Debug, Default, Clone)]
struct HeldState {
    keys: BTreeSet<u16>,
}

impl HeldState {
    fn apply(&mut self, events: &[InputEvent]) {
        for event in events {
            if event.ev_type != EV_KEY {
                continue;
            }
            match event.value {
                1 => {
                    self.keys.insert(event.code);
                }
                0 => {
                    self.keys.remove(&event.code);
                }
                _ => {}
            }
        }
    }

    fn release_events(&mut self) -> Vec<InputEvent> {
        if self.keys.is_empty() {
            return Vec::new();
        }
        let keys = std::mem::take(&mut self.keys);
        let mut events: Vec<InputEvent> = keys.into_iter().map(|code| InputEvent::key(code, 0)).collect();
        events.push(InputEvent::syn());
        events
    }
}

/// Destination for compiled input events.
pub trait InputSink: Send {
    fn emit(&mut self, events: &[InputEvent]) -> Result<(), String>;
}

/// Production sink creating a virtual uinput keyboard/mouse lazily.
pub struct UinputSink {
    device: Option<UinputDevice>,
}

impl UinputSink {
    pub fn new() -> Self {
        Self { device: None }
    }
}

impl Default for UinputSink {
    fn default() -> Self {
        Self::new()
    }
}

impl InputSink for UinputSink {
    fn emit(&mut self, events: &[InputEvent]) -> Result<(), String> {
        if events.is_empty() {
            return Ok(());
        }
        if self.device.is_none() {
            let device = UinputDevice::create(MACRO_DEVICE_NAME).map_err(|err| err.to_string())?;
            self.device = Some(device);
        }
        let result = self
            .device
            .as_mut()
            .expect("created above")
            .emit(events)
            .map_err(|err| err.to_string());
        if result.is_err() {
            // Recreate the virtual device on the next attempt (e.g. after a
            // suspend or device reset).
            self.device = None;
        }
        result
    }
}

/// Commands accepted by the playback thread.
#[derive(Debug)]
pub enum PlayerCommand {
    /// Trigger button pressed for `id`.
    Press { id: String, macro_: Arc<CompiledMacro> },
    /// Trigger button released for `id`.
    Release { id: String },
    /// Preview a macro once from the editor.
    PlayTest { request: u64, macro_: Arc<CompiledMacro> },
    /// Stop every active playback (permissions revoked, device disconnected...).
    StopAll,
    /// Stop the playback thread.
    Shutdown,
}

/// Errors and lifecycle notices sent back to the macro service.
#[derive(Debug, Clone)]
pub enum PlayerNotice {
    Error(String),
    Stopped {
        id: String,
        reason: String,
    },
    #[allow(dead_code)]
    Finished { id: String },
}

#[derive(Debug, Clone)]
pub struct PlayerHandle {
    tx: Sender<PlayerCommand>,
}

impl PlayerHandle {
    pub fn send(&self, command: PlayerCommand) -> Result<(), String> {
        self.tx
            .send(command)
            .map_err(|_| "Macro playback thread is not running".to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Press,
    Hold,
    Release,
}

struct Running {
    macro_: Arc<CompiledMacro>,
    phase: Phase,
    index: usize,
    loop_phase: bool,
    waiting_release: bool,
    test_request: Option<u64>,
    next_at: Instant,
    started: Instant,
    iterations: u32,
    held: HeldState,
}

impl Running {
    fn new(macro_: Arc<CompiledMacro>, now: Instant) -> Self {
        Self {
            macro_,
            phase: Phase::Press,
            index: 0,
            loop_phase: false,
            waiting_release: false,
            test_request: None,
            next_at: now,
            started: now,
            iterations: 1,
            held: HeldState::default(),
        }
    }

    fn steps(&self) -> &[PlannedStep] {
        match self.phase {
            Phase::Press => &self.macro_.press,
            Phase::Hold => &self.macro_.hold,
            Phase::Release => &self.macro_.release,
        }
    }

    fn enter_phase(&mut self, phase: Phase, loop_phase: bool, now: Instant) {
        self.phase = phase;
        self.index = 0;
        self.loop_phase = loop_phase;
        self.waiting_release = false;
        self.next_at = now;
    }
}

type NoticeFn = Box<dyn Fn(PlayerNotice) + Send + 'static>;

/// Spawns a playback thread with a freshly created command channel.
pub fn start_player(
    sink: Box<dyn InputSink>,
    notice: Box<dyn Fn(PlayerNotice) + Send + 'static>,
) -> Option<(PlayerHandle, JoinHandle<()>)> {
    let (tx, rx) = mpsc::channel();
    let handle = spawn_player(rx, sink, notice)?;
    Some((PlayerHandle { tx }, handle))
}

/// Spawns a playback thread with explicit safety limits (used by tests).
#[cfg(test)]
pub fn start_player_with_limits(
    sink: Box<dyn InputSink>,
    notice: Box<dyn Fn(PlayerNotice) + Send + 'static>,
    limits: PlaybackLimits,
) -> Option<(PlayerHandle, JoinHandle<()>)> {
    let (tx, rx) = mpsc::channel();
    let handle = spawn_player_with_limits(rx, sink, notice, limits)?;
    Some((PlayerHandle { tx }, handle))
}

/// Spawns the macro playback thread reading commands from `rx`.
pub fn spawn_player(
    rx: Receiver<PlayerCommand>,
    sink: Box<dyn InputSink>,
    notice: NoticeFn,
) -> Option<JoinHandle<()>> {
    spawn_player_with_limits(rx, sink, notice, PlaybackLimits::default())
}

fn spawn_player_with_limits(
    rx: Receiver<PlayerCommand>,
    mut sink: Box<dyn InputSink>,
    notice: NoticeFn,
    limits: PlaybackLimits,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("lxhub-macro-play".into())
        .spawn(move || run_player(rx, sink.as_mut(), notice, limits))
        .ok()
}

fn run_player(
    rx: Receiver<PlayerCommand>,
    sink: &mut dyn InputSink,
    notice: NoticeFn,
    limits: PlaybackLimits,
) {
    let mut active: HashMap<String, Running> = HashMap::new();
    let mut test_seq: u64 = 0;
    loop {
        let now = Instant::now();
        tick(&mut active, sink, now, &notice, &limits);
        let deadline = active
            .values()
            .filter(|running| !running.waiting_release)
            .map(|running| running.next_at)
            .min();
        let timeout = deadline
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_millis(100));
        match rx.recv_timeout(timeout) {
            Ok(PlayerCommand::Shutdown) => {
                release_all(&mut active, sink);
                break;
            }
            Ok(PlayerCommand::StopAll) => {
                release_all(&mut active, sink);
            }
            Ok(PlayerCommand::Release { id }) => {
                let remove = active
                    .get_mut(&id)
                    .map(|running| handle_release(running, Instant::now()))
                    .unwrap_or(false);
                if remove && let Some(mut running) = active.remove(&id) {
                    release_running_held(&mut running, sink);
                }
            }
            Ok(PlayerCommand::Press { id, macro_ }) => {
                if active.contains_key(&id) {
                    if macro_.mode == MacroMode::Toggle {
                        // Toggle: second click stops the loop and releases keys.
                        if let Some(mut running) = active.remove(&id) {
                            release_running_held(&mut running, sink);
                        }
                    }
                    // Other modes ignore a press while already playing to avoid
                    // re-entrant stacking from repeated button noise.
                    continue;
                }
                let now = Instant::now();
                let mut running = Running::new(macro_.clone(), now);
                match macro_.mode {
                    MacroMode::Once => {
                        if running.macro_.press.is_empty() {
                            continue;
                        }
                        running.enter_phase(Phase::Press, false, now);
                        active.insert(id, running);
                    }
                    MacroMode::Repeat => {
                        if running.macro_.press.is_empty() {
                            continue;
                        }
                        running.enter_phase(Phase::Press, true, now);
                        active.insert(id, running);
                    }
                    MacroMode::Toggle => {
                        if running.macro_.press.is_empty() {
                            continue;
                        }
                        running.enter_phase(Phase::Press, true, now);
                        active.insert(id, running);
                    }
                    MacroMode::Sequence => {
                        let phase = if !running.macro_.press.is_empty() {
                            Phase::Press
                        } else if !running.macro_.hold.is_empty() {
                            Phase::Hold
                        } else if !running.macro_.release.is_empty() {
                            Phase::Release
                        } else {
                            continue;
                        };
                        running.enter_phase(phase, phase == Phase::Hold, now);
                        active.insert(id, running);
                    }
                }
            }
            Ok(PlayerCommand::PlayTest { request, macro_ }) => {
                test_seq = test_seq.wrapping_add(1);
                let id = format!("__test__:{test_seq}");
                let now = Instant::now();
                let mut running = Running::new(macro_.clone(), now);
                running.test_request = Some(request);
                if !running.macro_.press.is_empty() {
                    running.enter_phase(Phase::Press, false, now);
                } else if !running.macro_.release.is_empty() {
                    running.enter_phase(Phase::Release, false, now);
                } else if !running.macro_.hold.is_empty() {
                    // A hold-only macro previews one hold pass.
                    running.enter_phase(Phase::Hold, false, now);
                } else {
                    notice(PlayerNotice::Error(
                        "Macro has no playable steps".to_string(),
                    ));
                    continue;
                }
                active.insert(id, running);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                release_all(&mut active, sink);
                break;
            }
        }
    }
}

fn release_running_held(running: &mut Running, sink: &mut dyn InputSink) {
    let events = running.held.release_events();
    if !events.is_empty() {
        let _ = sink.emit(&events);
    }
}

fn release_all(active: &mut HashMap<String, Running>, sink: &mut dyn InputSink) {
    let mut events = Vec::new();
    let mut any = false;
    for (_, mut running) in active.drain() {
        let release = running.held.release_events();
        if !release.is_empty() {
            any = true;
            for event in release {
                if event.ev_type == EV_KEY {
                    events.push(event);
                }
            }
        }
    }
    if any {
        events.push(InputEvent::syn());
        let _ = sink.emit(&events);
    }
}

/// Handles a trigger release. Returns `true` when the playback must stop and
/// be removed immediately.
fn handle_release(running: &mut Running, now: Instant) -> bool {
    if running.test_request.is_some() {
        return false;
    }
    match running.macro_.mode {
        MacroMode::Repeat => true,
        MacroMode::Toggle | MacroMode::Once => false,
        MacroMode::Sequence => {
            if running.phase == Phase::Press && !running.macro_.press.is_empty() {
                // Let a still-running On Press phase finish unless an On
                // Release phase is configured, which takes over right away.
                if !running.macro_.release.is_empty() {
                    running.enter_phase(Phase::Release, false, now);
                }
                return false;
            }
            if !running.macro_.release.is_empty() {
                running.enter_phase(Phase::Release, false, now);
                false
            } else if running.phase == Phase::Release {
                false
            } else {
                true
            }
        }
    }
}

fn tick(
    active: &mut HashMap<String, Running>,
    sink: &mut dyn InputSink,
    now: Instant,
    notice: &NoticeFn,
    limits: &PlaybackLimits,
) {
    let mut finished: Vec<String> = Vec::new();
    let ids: Vec<String> = active.keys().cloned().collect();
    for id in ids {
        let mut steps_processed = 0usize;
        loop {
            let Some(running) = active.get_mut(&id) else {
                break;
            };
            if running.waiting_release {
                break;
            }
            if now < running.next_at {
                break;
            }
            if steps_processed >= 500 {
                // Yield to commands if a macro has a huge zero-delay plan.
                break;
            }
            if running.macro_.mode != MacroMode::Once
                && running.test_request.is_none()
                && running.started.elapsed() >= limits.max_repeat_duration
            {
                let reason = format!(
                    "repeating macro ran longer than {} ms",
                    limits.max_repeat_duration.as_millis()
                );
                let _ = notice(PlayerNotice::Stopped {
                    id: id.clone(),
                    reason,
                });
                finished.push(id.clone());
                break;
            }
            steps_processed += 1;

            let step_len = running.steps().len();
            if running.index >= step_len {
                match advance_phase(running, now, limits) {
                    PhaseResult::Continue => continue,
                    PhaseResult::Finished => {
                        finished.push(id.clone());
                        break;
                    }
                    PhaseResult::SafetyStop => {
                        let reason = format!(
                            "repeating macro exceeded {} iterations",
                            limits.max_repeat_iterations
                        );
                        let _ = notice(PlayerNotice::Stopped {
                            id: id.clone(),
                            reason,
                        });
                        finished.push(id.clone());
                        break;
                    }
                }
            }

            let step = running.steps()[running.index].clone();
            if !step.events.is_empty() {
                if let Err(err) = sink.emit(&step.events) {
                    let _ = notice(PlayerNotice::Error(format!(
                        "Macro playback failed: {err}"
                    )));
                    finished.push(id.clone());
                    break;
                }
                running.held.apply(&step.events);
            }
            running.index += 1;
            let step_now = Instant::now();
            running.next_at = step_now + Duration::from_millis(u64::from(step.delay_ms));
        }
    }
    for id in finished {
        if let Some(mut running) = active.remove(&id) {
            release_running_held(&mut running, sink);
            let _ = notice(PlayerNotice::Finished { id });
        }
    }
}

enum PhaseResult {
    Continue,
    Finished,
    SafetyStop,
}

fn advance_phase(running: &mut Running, now: Instant, limits: &PlaybackLimits) -> PhaseResult {
    let is_test = running.test_request.is_some();
    if running.loop_phase {
        if running.iterations >= limits.max_repeat_iterations {
            return PhaseResult::SafetyStop;
        }
        running.iterations = running.iterations.saturating_add(1);
        let total: u64 = running
            .steps()
            .iter()
            .map(|entry| u64::from(entry.delay_ms))
            .sum();
        let gap = u64::from(limits.min_repeat_interval_ms).saturating_sub(total);
        running.index = 0;
        running.next_at = now.max(Instant::now()) + Duration::from_millis(gap);
        return PhaseResult::Continue;
    }
    match running.phase {
        Phase::Press => {
            if is_test {
                if running.macro_.mode == MacroMode::Sequence
                    && !running.macro_.release.is_empty()
                {
                    running.enter_phase(Phase::Release, false, now);
                    return PhaseResult::Continue;
                }
                return PhaseResult::Finished;
            }
            match running.macro_.mode {
                MacroMode::Sequence => {
                    if !running.macro_.hold.is_empty() {
                        running.enter_phase(Phase::Hold, true, now);
                        PhaseResult::Continue
                    } else if !running.macro_.release.is_empty() {
                        // Wait for the button release to run On Release.
                        running.waiting_release = true;
                        PhaseResult::Continue
                    } else {
                        PhaseResult::Finished
                    }
                }
                MacroMode::Once => PhaseResult::Finished,
                MacroMode::Repeat | MacroMode::Toggle => {
                    running.enter_phase(Phase::Press, true, now);
                    PhaseResult::Continue
                }
            }
        }
        Phase::Hold => {
            if running.waiting_release {
                PhaseResult::Continue
            } else if is_test {
                PhaseResult::Finished
            } else if !running.macro_.release.is_empty() {
                running.enter_phase(Phase::Release, false, now);
                PhaseResult::Continue
            } else {
                PhaseResult::Finished
            }
        }
        Phase::Release => PhaseResult::Finished,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;
    use lxhub_core::{Key, KeyModifiers, KeyboardBinding, MouseAction};
    use crate::macros::{MacroStep};

    #[derive(Clone)]
    pub struct RecordingSink {
        pub events: Arc<Mutex<Vec<(Duration, InputEvent)>>>,
        start: Instant,
    }

    impl RecordingSink {
        pub fn new() -> Self {
            Self {
                events: Arc::new(Mutex::new(Vec::new())),
                start: Instant::now(),
            }
        }

        pub fn snapshot(&self) -> Vec<(Duration, InputEvent)> {
            self.events.lock().unwrap().clone()
        }
    }

    impl InputSink for RecordingSink {
        fn emit(&mut self, events: &[InputEvent]) -> Result<(), String> {
            let now = self.start.elapsed();
            let mut buffer = self.events.lock().unwrap();
            for event in events {
                buffer.push((now, *event));
            }
            Ok(())
        }
    }

    fn key_step(key: Key, delay_ms: u16) -> MacroStep {
        MacroStep::Key {
            binding: KeyboardBinding::new(KeyModifiers::NONE, key),
            delay_ms,
        }
    }

    fn definition(id: &str, mode: MacroMode, steps: Vec<MacroStep>) -> MacroDefinition {
        MacroDefinition {
            id: id.into(),
            name: id.into(),
            mode,
            steps,
            sequence: None,
        }
    }

    type TestRig = (
        PlayerHandle,
        Arc<Mutex<Vec<PlayerNotice>>>,
        JoinHandle<()>,
        mpsc::Sender<PlayerCommand>,
    );

    fn spawn_test(sink: RecordingSink) -> TestRig {
        spawn_test_with_limits(sink, PlaybackLimits::default())
    }

    fn spawn_test_with_limits(sink: RecordingSink, limits: PlaybackLimits) -> TestRig {
        let (tx, rx) = mpsc::channel();
        let notices = Arc::new(Mutex::new(Vec::new()));
        let captured = notices.clone();
        let handle = spawn_player_with_limits(
            rx,
            Box::new(sink.clone()),
            Box::new(move |notice| captured.lock().unwrap().push(notice)),
            limits,
        )
        .expect("player thread");
        (PlayerHandle { tx: tx.clone() }, notices, handle, tx)
    }

    fn wait_for_event_count(sink: &RecordingSink, count: usize, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if sink.snapshot().len() >= count {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    fn wait_for_key_state(sink: &RecordingSink, code: u16, value: i32, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if sink
                .snapshot()
                .iter()
                .any(|(_, ev)| ev.ev_type == EV_KEY && ev.code == code && ev.value == value)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    #[test]
    fn compiles_all_step_kinds_and_sequence_phases() {
        let mut def = definition(
            "seq",
            MacroMode::Sequence,
            vec![key_step(Key::A, 5)],
        );
        def.sequence = Some(crate::macros::MacroSequence {
            on_press: vec![MacroStep::KeyDown {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::LeftCtrl),
                delay_ms: 10,
            }],
            on_hold: vec![MacroStep::Button {
                action: MouseAction::Left,
                delay_ms: 20,
            }],
            on_release: vec![MacroStep::KeyUp {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::LeftCtrl),
                delay_ms: 0,
            }],
        });
        let compiled = CompiledMacro::compile(&def).unwrap();
        assert_eq!(compiled.press.len(), 1);
        assert_eq!(compiled.hold.len(), 2);
        assert_eq!(compiled.release.len(), 1);
        assert!(compiled.event_count() >= 6);
    }

    #[test]
    fn lmb_once_click_is_single_btn_left_down_delay_up_without_loop() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "lmb",
                MacroMode::Once,
                vec![MacroStep::Button {
                    action: MouseAction::Left,
                    delay_ms: 0,
                }],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "trigger:1".into(),
                macro_: compiled,
            })
            .unwrap();
        assert!(
            wait_for_event_count(&sink, 4, 300),
            "LMB click emits down+syn and up+syn"
        );
        std::thread::sleep(Duration::from_millis(250));
        let events = sink.snapshot();
        let key_events: Vec<(Duration, InputEvent)> = events
            .iter()
            .copied()
            .filter(|(_, ev)| ev.ev_type == EV_KEY)
            .collect();
        assert_eq!(key_events.len(), 2, "exactly one BTN_LEFT down and up: {key_events:?}");
        assert_eq!(key_events[0].1, InputEvent::key(0x110, 1), "BTN_LEFT down");
        assert_eq!(key_events[1].1, InputEvent::key(0x110, 0), "BTN_LEFT up");
        let gap = key_events[1].0.saturating_sub(key_events[0].0);
        assert!(
            gap >= Duration::from_millis(8),
            "DOWN -> delay -> UP enforced, gap={gap:?}"
        );
        assert_eq!(events.len(), 4, "no repeated clicks after No Repeat finishes");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn no_repeat_plays_once_and_ignores_second_press_while_running() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "once",
                MacroMode::Once,
                vec![key_step(Key::A, 40), key_step(Key::B, 0)],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "k1".into(),
                macro_: compiled.clone(),
            })
            .unwrap();
        assert!(wait_for_event_count(&sink, 3, 200), "first key events emitted");
        // A second press while the macro is still playing must not restart it.
        player
            .send(PlayerCommand::Press {
                id: "k1".into(),
                macro_: compiled,
            })
            .unwrap();
        assert!(wait_for_event_count(&sink, 4, 500), "second key emitted");
        std::thread::sleep(Duration::from_millis(90));
        let events = sink.snapshot();
        let a_downs = events
            .iter()
            .filter(|(_, ev)| ev.code == 30 && ev.value == 1)
            .count();
        assert_eq!(a_downs, 1, "no stacked re-trigger while running");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn repeat_while_holding_loops_until_release() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "repeat",
                MacroMode::Repeat,
                vec![key_step(Key::A, 15)],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "k2".into(),
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(140));
        let before = sink.snapshot().len();
        player.send(PlayerCommand::Release { id: "k2".into() }).unwrap();
        std::thread::sleep(Duration::from_millis(40));
        let after_release = sink.snapshot().len();
        std::thread::sleep(Duration::from_millis(100));
        let later = sink.snapshot().len();
        assert!(before >= 6, "repeat looped while held: {before}");
        assert_eq!(
            after_release, later,
            "no events after release (before {before}, release {after_release}, later {later})"
        );
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn toggle_starts_and_stops_on_presses() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "toggle",
                MacroMode::Toggle,
                vec![key_step(Key::A, 10)],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "k3".into(),
                macro_: compiled.clone(),
            })
            .unwrap();
        player.send(PlayerCommand::Release { id: "k3".into() }).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        let running = sink.snapshot().len();
        assert!(running >= 4, "toggle loop running");
        player
            .send(PlayerCommand::Press {
                id: "k3".into(),
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(15));
        let stopped = sink.snapshot().len();
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(
            stopped,
            sink.snapshot().len(),
            "second press stops the toggle loop"
        );
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn sequence_runs_press_hold_and_release_phases() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let mut def = definition("seq", MacroMode::Sequence, Vec::new());
        def.sequence = Some(crate::macros::MacroSequence {
            on_press: vec![key_step(Key::A, 5)],
            on_hold: vec![key_step(Key::B, 15)],
            on_release: vec![key_step(Key::C, 0)],
        });
        let compiled = Arc::new(CompiledMacro::compile(&def).unwrap());
        player
            .send(PlayerCommand::Press {
                id: "k4".into(),
                macro_: compiled,
            })
            .unwrap();
        assert!(wait_for_event_count(&sink, 8, 250), "press+hold events");
        std::thread::sleep(Duration::from_millis(40));
        player.send(PlayerCommand::Release { id: "k4".into() }).unwrap();
        std::thread::sleep(Duration::from_millis(40));
        let events = sink.snapshot();
        let codes: Vec<u16> = events
            .iter()
            .filter(|(_, ev)| ev.value == 1 && ev.ev_type == 1)
            .map(|(_, ev)| ev.code)
            .collect();
        // A = 30 pressed, B = 48 pressed, C = 46 released.
        assert!(codes.first() == Some(&30), "on-press first: {codes:?}");
        assert!(codes.contains(&48), "hold phase runs: {codes:?}");
        assert!(codes.contains(&46), "release phase runs: {codes:?}");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn zero_delay_repeat_does_not_busy_spin_without_events() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "zero",
                MacroMode::Repeat,
                vec![MacroStep::Delay { delay_ms: 0 }],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "k5".into(),
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(80));
        player.send(PlayerCommand::Release { id: "k5".into() }).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(sink.snapshot().is_empty());
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn zero_delay_repeat_enforces_minimum_interval() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "spin",
                MacroMode::Repeat,
                vec![MacroStep::Button {
                    action: MouseAction::Left,
                    delay_ms: 0,
                }],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "spin".into(),
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(230));
        player.send(PlayerCommand::Release { id: "spin".into() }).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let downs = sink
            .snapshot()
            .iter()
            .filter(|(_, ev)| ev.ev_type == EV_KEY && ev.code == 0x110 && ev.value == 1)
            .count();
        // ~230 ms with a 50 ms minimum interval gives at most ~5 iterations.
        assert!(downs >= 2, "macro looped: {downs}");
        assert!(downs <= 6, "minimum repeat interval enforced, got {downs} clicks");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn repeating_modes_stop_at_hard_iteration_limit_and_release_keys() {
        let sink = RecordingSink::new();
        let limits = PlaybackLimits {
            min_repeat_interval_ms: 20,
            max_repeat_iterations: 3,
            max_repeat_duration: Duration::from_secs(5),
        };
        let (player, notices, handle, tx) = spawn_test_with_limits(sink.clone(), limits);
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "toggle-cap",
                MacroMode::Toggle,
                vec![MacroStep::Button {
                    action: MouseAction::Left,
                    delay_ms: 0,
                }],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "cap".into(),
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let events = sink.snapshot();
        let downs = events
            .iter()
            .filter(|(_, ev)| ev.ev_type == EV_KEY && ev.code == 0x110 && ev.value == 1)
            .count();
        let ups = events
            .iter()
            .filter(|(_, ev)| ev.ev_type == EV_KEY && ev.code == 0x110 && ev.value == 0)
            .count();
        assert_eq!(downs, 3, "hard iteration cap stops toggle loop");
        assert_eq!(ups, 3, "every down got its up after safety stop");
        let stopped = notices
            .lock()
            .unwrap()
            .iter()
            .any(|notice| matches!(notice, PlayerNotice::Stopped { .. }));
        assert!(stopped, "safety stop notice emitted");
        let count = sink.snapshot().len();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count, sink.snapshot().len(), "no events after safety stop");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn repeating_modes_stop_at_hard_duration_limit() {
        let sink = RecordingSink::new();
        let limits = PlaybackLimits {
            min_repeat_interval_ms: 20,
            max_repeat_iterations: 10_000,
            max_repeat_duration: Duration::from_millis(80),
        };
        let (player, notices, handle, tx) = spawn_test_with_limits(sink.clone(), limits);
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "dur-cap",
                MacroMode::Repeat,
                vec![key_step(Key::A, 0)],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "dur".into(),
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(260));
        let stopped = notices
            .lock()
            .unwrap()
            .iter()
            .any(|notice| matches!(notice, PlayerNotice::Stopped { reason, .. } if reason.contains("longer than")));
        assert!(stopped, "duration safety limit emitted a stop notice");
        let count = sink.snapshot().len();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count, sink.snapshot().len(), "loop stopped after duration cap");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn stop_all_releases_held_key_down_steps() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "hold",
                MacroMode::Once,
                vec![
                    MacroStep::KeyDown {
                        binding: KeyboardBinding::new(KeyModifiers::NONE, Key::LeftCtrl),
                        delay_ms: 20,
                    },
                    MacroStep::Delay { delay_ms: 5000 },
                ],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "hold".into(),
                macro_: compiled,
            })
            .unwrap();
        assert!(wait_for_key_state(&sink, 29, 1, 200), "ctrl down emitted");
        player.send(PlayerCommand::StopAll).unwrap();
        assert!(
            wait_for_key_state(&sink, 29, 0, 200),
            "StopAll releases held KEY_LEFTCTRL"
        );
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn shutdown_releases_held_virtual_keys() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "hold2",
                MacroMode::Once,
                vec![
                    MacroStep::KeyDown {
                        binding: KeyboardBinding::new(KeyModifiers::NONE, Key::LeftShift),
                        delay_ms: 20,
                    },
                    MacroStep::Delay { delay_ms: 5000 },
                ],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "hold2".into(),
                macro_: compiled,
            })
            .unwrap();
        assert!(wait_for_key_state(&sink, 42, 1, 200), "shift down emitted");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
        assert!(
            sink.snapshot()
                .iter()
                .any(|(_, ev)| ev.ev_type == EV_KEY && ev.code == 42 && ev.value == 0),
            "Shutdown released KEY_LEFTSHIFT before exiting"
        );
    }

    #[test]
    fn toggle_stop_releases_held_key_down() {
        let sink = RecordingSink::new();
        let (player, _notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "toggle-hold",
                MacroMode::Toggle,
                vec![MacroStep::KeyDown {
                    binding: KeyboardBinding::new(KeyModifiers::NONE, Key::LeftAlt),
                    delay_ms: 30,
                }],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::Press {
                id: "th".into(),
                macro_: compiled.clone(),
            })
            .unwrap();
        assert!(wait_for_key_state(&sink, 56, 1, 200), "alt down emitted");
        player
            .send(PlayerCommand::Press {
                id: "th".into(),
                macro_: compiled,
            })
            .unwrap();
        assert!(
            wait_for_key_state(&sink, 56, 0, 200),
            "second toggle press released held KEY_LEFTALT"
        );
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }

    #[test]
    fn play_test_runs_one_pass_and_finishes() {
        let sink = RecordingSink::new();
        let (player, notices, handle, tx) = spawn_test(sink.clone());
        let compiled = Arc::new(
            CompiledMacro::compile(&definition(
                "test",
                MacroMode::Repeat,
                vec![key_step(Key::D, 10)],
            ))
            .unwrap(),
        );
        player
            .send(PlayerCommand::PlayTest {
                request: 1,
                macro_: compiled,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(60));
        let count = sink.snapshot().len();
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(count, sink.snapshot().len(), "test preview runs once");
        assert!(count >= 4);
        let finished = notices
            .lock()
            .unwrap()
            .iter()
            .any(|notice| matches!(notice, PlayerNotice::Finished { .. }));
        assert!(finished, "test playback finished notice emitted");
        let _ = tx.send(PlayerCommand::Shutdown);
        let _ = handle.join();
    }
}

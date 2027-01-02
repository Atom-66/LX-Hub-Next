//! `lxhub` command-line interface for LX-Hub-Next.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

mod backup;
mod commands;
mod device;
mod diagnose;

/// Command-line control for Logitech HID++ mice.
#[derive(Debug, Parser)]
#[command(
    name = "lxhub",
    version,
    about = "LX-Hub-Next command-line control for Logitech HID++ mice"
)]
pub struct Cli {
    /// Path to a hidraw device node (defaults to auto-detecting a Logitech HID++ node).
    #[arg(long, global = true, value_name = "PATH")]
    pub device: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// List discovered hidraw nodes and matched mouse models.
    Devices,
    /// Probe the selected device and print a privacy-safe capability report.
    Diagnose,
    /// Show device name, firmware, battery, and onboard profile descriptor.
    Info,
    /// List onboard profiles, or dump one profile sector as JSON/hex.
    Profiles {
        /// Sector to read instead of listing the profile directory.
        #[arg(long)]
        sector: Option<u16>,
        /// Print raw sector bytes as hex (requires --sector).
        #[arg(long, requires = "sector")]
        raw: bool,
    },
    /// List HID++ 0x1b04 reprogrammable controls, their CIDs and reporting state.
    Controls,
    /// Read or change sensor DPI.
    Dpi {
        /// New DPI value; omit to print the current value.
        value: Option<u16>,
        /// Sensor index.
        #[arg(long, default_value_t = 0)]
        sensor: u8,
        /// List supported DPI values instead of reading/setting.
        #[arg(long, conflicts_with = "value")]
        list: bool,
    },
    /// Read or change the polling rate in Hz.
    Rate {
        /// New polling rate in Hz (125, 250, 500, 1000); omit to print current.
        hz: Option<u16>,
    },
    /// Back up onboard profiles to a JSON file.
    Backup {
        /// Destination JSON path.
        path: PathBuf,
    },
    /// Restore onboard profiles from a JSON backup.
    Restore {
        /// Source JSON path.
        path: PathBuf,
    },
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let device = cli.device.as_deref();
    let result = match cli.command {
        Command::Devices => commands::devices(),
        Command::Diagnose => diagnose::run(device),
        Command::Info => commands::info(device),
        Command::Profiles { sector, raw } => commands::profiles(device, sector, raw),
        Command::Controls => commands::controls(device),
        Command::Dpi {
            value,
            sensor,
            list,
        } => commands::dpi(device, value, sensor, list),
        Command::Rate { hz } => commands::rate(device, hz),
        Command::Backup { path } => backup::backup(device, &path),
        Command::Restore { path } => backup::restore(device, &path),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

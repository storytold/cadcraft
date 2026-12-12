use crate::output::OutputError;
use crate::perf::PerfError;
use crate::roundtrip::RoundtripError;
use crate::run::RunError;

/// Why a subcommand failed: printed as `error: {e}`, exit 1.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CliError {
    #[error(transparent)]
    Engine(#[from] cadcraft_engine::EngineError),
    #[error(transparent)]
    Doc(#[from] cadcraft_engine::doc::DocError),
    #[error(transparent)]
    Format(#[from] cadcraft_io::IoError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Run(#[from] RunError),
    #[error(transparent)]
    Output(#[from] OutputError),
    #[error(transparent)]
    Perf(#[from] PerfError),
    #[error(transparent)]
    Roundtrip(#[from] RoundtripError),
    /// The engine and io crates take file names as text.
    #[error("{}: the file name is not valid Unicode", .0.display())]
    NotUnicode(std::path::PathBuf),
    /// `mcp --connect`: no window that keeps agents to its folders takes agents at `addr`.
    #[error("cannot connect to {addr}: {why}")]
    McpWindow { addr: String, why: String },
    /// An `--automation-*-root` that cannot be opened (missing, a file, a link that escapes).
    #[error("{0}")]
    AutomationRoots(String),
}

pub(crate) type Result<T = (), E = CliError> = std::result::Result<T, E>;

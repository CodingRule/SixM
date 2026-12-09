//! What the SixM launcher does, without a window.
//!
//! The launcher is a desktop app (`launcher/`), and everything in it that is
//! not drawing lives here so it can be tested without one:
//!
//!   - [`settings`]: the player's name, master lists, favourites and history;
//!   - [`browser`]: reading master lists and looking at single servers;
//!   - [`console`]: the command line (`connect`, `disconnect`, `native`, ...);
//!   - [`session`]: one connection to a game server, on its own thread;
//!   - [`runtime`]: optional, separate programs that run the game, for development;
//!   - [`Launcher`]: all of them behind one handle.
//!
//! It is built on SixM's own crates only: `sixm-client` for the connection
//! and client-side Lua, `sixm-master` for the list protocol.

pub mod browser;
pub mod console;
pub mod launcher;
pub mod runtime;
pub mod session;
pub mod settings;

pub use launcher::{Effect, Launcher, RuntimeSummary};
pub use session::{Event, Level, SessionState, Status};
pub use settings::Settings;

/// The port a game server listens on unless told otherwise.
pub const DEFAULT_GAME_PORT: u16 = sixm_client::DEFAULT_PORT;

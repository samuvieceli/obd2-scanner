//! Read-only access for an AI assistant (Claude Desktop) to the recordings.
//!
//! The user turns it on in Settings → AI. From then on the program keeps an
//! **encrypted copy** of the recordings in an `ia` folder of its data folder
//! ([`store`]); the AI reads that copy through a small query server that
//! only answers questions and never writes, deletes or talks to the car.
//! Everything that leaves the program first goes through the **privacy
//! filter** ([`privacy`]): in the default *Private* mode the chassis number
//! (VIN), the profile name and any location are removed; exact dates stay.
//!
//! Pieces:
//! - [`crypto`]: encryption of the files (XChaCha20-Poly1305) with a random
//!   key that Windows protects for the user (DPAPI), no password to type.
//! - [`store`]: the folder itself: settings, list of recordings, files.
//! - [`privacy`]: what the AI may see.
//! - [`log`]: the list of what the AI asked for, which the user can read.
//! - [`debug`]: the debug mode diary (adapter traffic, errors, screens),
//!   exported as a `.zip` or read by the AI, through the same privacy switch.
//!
//! Honest limit, also told to the user before turning it on: the encryption
//! protects the files at rest (a copied folder, a stolen disk, a cloud
//! backup). A program running under the same Windows user can ask Windows
//! for the key just like this program does, and whatever the AI has read
//! has already left the computer.

pub mod crypto;
pub mod debug;
pub mod log;
pub mod mcp;
pub mod privacy;
pub mod saved;
pub mod store;
pub mod tools;

pub use privacy::Privacy;
pub use store::{Config, Entry, Scope, Store};

/// Errors of this crate. The messages are for the log and for developers;
/// the screens show their own translated text for each kind.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad data: {0}")]
    Json(#[from] serde_json::Error),
    /// A file was changed or damaged after it was written, or belongs to
    /// another key.
    #[error("a file of the AI folder is damaged or was changed")]
    Damaged,
    /// Windows could not give the key back (other user, other computer,
    /// Windows reinstalled). The folder must be created again.
    #[error("the key of the AI folder cannot be read on this account")]
    KeyUnreadable,
    #[error("the operating system gave no random numbers")]
    Random,
    #[error("no recording with this id")]
    NotFound,
    #[error("access for the AI is turned off")]
    Disabled,
}

pub type Result<T> = std::result::Result<T, Error>;

//! The plain types of `residue-core` that the listener needs, and a time.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    LocalMachine,
    CurrentUser,
}

#[derive(Debug, Clone)]
pub struct Key {
    pub hive: Hive,
    pub path: String,
}

#[derive(Debug, Clone)]
pub enum Change {
    Started { parent: u32, image: String },
    Ended,
    Created { path: String, folder: bool },
    Renamed { from: Option<String>, to: String },
    Deleted { path: String },
    KeyCreated { key: Key },
    KeyDeleted { key: Key },
}

#[derive(Debug, Clone)]
pub struct Event {
    pub pid: u32,
    /// 100 ns since 1601, from the kernel.
    pub time: i64,
    pub change: Change,
}

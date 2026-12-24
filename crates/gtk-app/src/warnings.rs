//! The warnings of the crates this program uses, on its standard error
//! beside its own: a crate says one through `log`, which drops it while no
//! logger is set.
use log::{LevelFilter, Log, Metadata, Record};

struct StandardError;

impl Log for StandardError {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= LevelFilter::Warn
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("bigsound-app: {}", record.args());
        }
    }

    fn flush(&self) {}
}

/// Print the warnings and errors told through `log` from here on.
pub fn print() {
    if log::set_logger(&StandardError).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}

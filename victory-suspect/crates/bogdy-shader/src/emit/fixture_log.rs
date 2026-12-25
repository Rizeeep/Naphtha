//! For tests only: with `SUSPECT_FIXTURE_LOG` naming a file, every container a test
//! finishes (`shader::Shader::finish`) appends one line there: the test's thread name, the
//! number of the container within that test, the BLAKE3 of its bytes, and the static counts
//! of the module written (instructions, `dx.op` calls, raw buffer reads, barriers, blocks).
//!
//! Two runs of the whole suite then show that a change keeps every fixture's DXIL byte for
//! byte (same hashes with the new switches off) and how much each switch removes (counts
//! with it on). Only the repository's own synthetic programs are translated by the tests.

use std::cell::Cell;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

/// The static counts of a finished module (`bitcode::Module::static_counts`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub insts: usize,
    pub calls: usize,
    pub raw_reads: usize,
    pub barriers: usize,
    pub blocks: usize,
}

thread_local! {
    static SEQ: Cell<u32> = const { Cell::new(0) };
    static LAST: Cell<Option<Counts>> = const { Cell::new(None) };
}

/// The counts of the last container this thread finished (also without a log file).
pub(crate) fn last() -> Option<Counts> {
    LAST.get()
}

fn sink() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("SUSPECT_FIXTURE_LOG")?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    })
    .as_ref()
}

/// Appends the line of a finished container (see the module notes).
pub(crate) fn record(container: &[u8], counts: Counts) {
    LAST.set(Some(counts));
    let Some(file) = sink() else { return };
    let seq = SEQ.with(|s| {
        let n = s.get();
        s.set(n + 1);
        n
    });
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("?");
    let hash = blake3::hash(container);
    let line = format!(
        "{name}\t{seq}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        hash.to_hex(),
        counts.insts,
        counts.calls,
        counts.raw_reads,
        counts.barriers,
        counts.blocks
    );
    if let Ok(mut f) = file.lock() {
        let _ = f.write_all(line.as_bytes());
    }
}

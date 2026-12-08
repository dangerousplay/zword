//! A32 golden vectors: every exact lift must agree with an ARM926 run.
//!
//! `tests/fixtures/arm32_semantics/vectors.json.gz` holds one-instruction
//! cases run under `qemu-arm -cpu arm926` from random register, flag and
//! memory states (see that directory's README). Each case whose lift is
//! exact is evaluated here from the same state; registers, NZCV, the memory
//! window and the control transfer must all match. Lifts that are not exact
//! are counted, not checked: the test measures them, it does not require
//! them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;

use serde::Deserialize;

use super::eval::{self, Control, Exec, Machine, Nzcv, Stop, Writes};
use super::memory::{Loader, Memory, Region, RegionKind};
use crate::analysis::InstructionRecord;
use crate::arm32::ArmMode;
use crate::ir::{ARMV5_IR_SCHEMA_VERSION, LiftStatus, lift_arm32_record};

const VECTORS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/arm32_semantics/vectors.json.gz"
);

#[derive(Deserialize)]
struct Document {
    schema: u32,
    code_address: u64,
    memory_base: u64,
    memory_size: usize,
    faulted: usize,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    form: String,
    word: String,
    #[serde(rename = "in")]
    registers: [u32; 15],
    nzcv: u8,
    seed: u32,
    /// Words written over the window after the seed fill: offset, value.
    #[serde(default)]
    patch: Vec<(usize, u32)>,
    out: Expected,
}

#[derive(Deserialize)]
struct Expected {
    /// Registers that changed, by number.
    regs: BTreeMap<u8, u32>,
    nzcv: u8,
    /// Memory bytes that changed: offset into the window, new value.
    memory: Vec<(usize, u8)>,
}

/// What became of one case.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Agree,
    Disagree,
    /// The lift is partial or opaque.
    NotExact,
    /// The evaluator stopped on an effect or value it does not model.
    Unmodeled,
    /// A flag the hardware defines is left undefined by the lift.
    UndefinedFlag,
}

#[derive(Default)]
struct Tally {
    agree: usize,
    disagree: usize,
    not_exact: usize,
    unmodeled: usize,
    undefined_flag: usize,
}

impl Tally {
    fn add(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Agree => self.agree += 1,
            Outcome::Disagree => self.disagree += 1,
            Outcome::NotExact => self.not_exact += 1,
            Outcome::Unmodeled => self.unmodeled += 1,
            Outcome::UndefinedFlag => self.undefined_flag += 1,
        }
    }

    fn total(&self) -> usize {
        self.agree + self.disagree + self.not_exact + self.unmodeled + self.undefined_flag
    }
}

/// The memory window's initial bytes: xorshift32 from the case seed, the
/// generator `gen.py` uses.
fn window(seed: u32, size: usize) -> Vec<u8> {
    let mut state = seed;
    (0..size)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

/// The window a case starts from: the seed fill, then the case's patches.
fn initial_window(case: &Case, size: usize) -> Vec<u8> {
    let mut bytes = window(case.seed, size);
    for &(offset, word) in &case.patch {
        bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn nzcv_of(bits: u8) -> Nzcv {
    Nzcv {
        n: Some(bits & 8 != 0),
        z: Some(bits & 4 != 0),
        c: Some(bits & 2 != 0),
        v: Some(bits & 1 != 0),
    }
}

fn nzcv_bits(flags: Nzcv) -> Option<u8> {
    let bit = |flag: Option<bool>, value: u8| flag.map(|set| if set { value } else { 0 });
    Some(bit(flags.n, 8)? | bit(flags.z, 4)? | bit(flags.c, 2)? | bit(flags.v, 1)?)
}

/// Run one case; on disagreement, the differing state.
fn run(document: &Document, case: &Case) -> (Outcome, String) {
    let word = u32::from_str_radix(&case.word, 16).expect("vector word is hexadecimal");
    let next = document.code_address + 4;
    let record = InstructionRecord {
        address: document.code_address,
        size: 4,
        bytes: word
            .to_le_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        text: String::new(),
        flow: "next".to_owned(),
        successors: vec![next],
        jump_table: None,
        go_call: None,
        thumb_it: None,
        pe_import: None,
        xbe_kernel_import: None,
    };
    let lifted = lift_arm32_record(&record, ArmMode::Arm, ARMV5_IR_SCHEMA_VERSION);
    if lifted.status != LiftStatus::Exact {
        return (Outcome::NotExact, String::new());
    }

    let mut machine = Machine::default();
    for (number, value) in case.registers.iter().enumerate() {
        machine.set(&format!("arm_r{number}"), u128::from(*value));
    }
    machine.nzcv = nzcv_of(case.nzcv);
    let initial = initial_window(case, document.memory_size);
    let mut memory = Memory::new(Loader::new(None), 1 << 20, 1 << 20);
    memory
        .map(Region {
            start: document.memory_base,
            end: document.memory_base + document.memory_size as u64,
            writable: true,
            kind: RegionKind::Buffer { argument: 0 },
            freed: false,
        })
        .expect("the memory window maps");
    memory.init(document.memory_base, &initial);

    let mut exec = Exec::new(&machine, &mut memory, next, false, 1, Writes::default());
    let ran = exec.run(&lifted.effects);
    let (control, _, _, mut writes) = exec.finish();
    match ran {
        Ok(()) => {}
        Err(Stop::Unmodeled(reason) | Stop::Undefined(reason)) => {
            return (Outcome::Unmodeled, reason);
        }
        Err(Stop::Memory(error)) => return (Outcome::Disagree, format!("memory fault {error:?}")),
        Err(other) => return (Outcome::Disagree, format!("stopped: {other:?}")),
    }
    if let Err(stop) = eval::commit(&mut writes, &mut machine, &mut memory, false) {
        return (Outcome::Disagree, format!("commit failed: {stop:?}"));
    }

    let mut differences = String::new();
    // A return case loads the trampoline's continuation into PC, so every
    // agreeing case continues at the next word.
    if !matches!(control, Control::Next)
        && control != Control::Jump(next)
        && control != Control::Return(next)
    {
        let _ = write!(differences, " control {control:?};");
    }
    for (number, before) in case.registers.iter().enumerate() {
        let want = case
            .out
            .regs
            .get(&(number as u8))
            .copied()
            .unwrap_or(*before);
        let got = machine.register(&format!("arm_r{number}")) as u32;
        if got != want {
            let _ = write!(differences, " r{number} {got:#010x} != {want:#010x};");
        }
    }
    let mut expected = initial;
    for &(offset, byte) in &case.out.memory {
        expected[offset] = byte;
    }
    let got = memory.peek(document.memory_base, document.memory_size);
    for (offset, (got, want)) in got.iter().zip(&expected).enumerate() {
        if got != want {
            let _ = write!(differences, " mem[{offset:#x}] {got:#04x} != {want:#04x};");
        }
    }
    let flags = nzcv_bits(machine.nzcv);
    if let Some(flags) = flags
        && flags != case.out.nzcv
    {
        let _ = write!(differences, " nzcv {flags:04b} != {:04b};", case.out.nzcv);
    }
    if !differences.is_empty() {
        return (Outcome::Disagree, differences);
    }
    if flags.is_none() {
        return (Outcome::UndefinedFlag, format!("{:?}", machine.nzcv));
    }
    (Outcome::Agree, String::new())
}

fn load() -> Document {
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(VECTORS).expect("golden vectors exist"))
        .read_to_string(&mut text)
        .expect("golden vectors are gzip text");
    let document: Document = serde_json::from_str(&text).expect("golden vectors parse");
    assert_eq!(document.schema, 1);
    assert_eq!(document.faulted, 0, "vectors keep only completed cases");
    document
}

fn report(document: &Document) -> (BTreeMap<&str, Tally>, Vec<String>) {
    let mut forms: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut failures = Vec::new();
    for case in &document.cases {
        let (outcome, detail) = run(document, case);
        forms.entry(case.form.as_str()).or_default().add(outcome);
        if outcome == Outcome::Disagree {
            failures.push(format!(
                "{} {} in={:x?} nzcv={:04b} seed={}:{detail}",
                case.form, case.word, case.registers, case.nzcv, case.seed
            ));
        }
    }
    (forms, failures)
}

#[test]
fn arm32_golden_vectors_agree_with_arm926() {
    let document = load();
    let (forms, failures) = report(&document);
    let mut total = Tally::default();
    let mut table =
        String::from("form | cases | agree | disagree | not exact | unmodeled | undefined flag\n");
    for (form, tally) in &forms {
        let _ = writeln!(
            table,
            "{form} | {} | {} | {} | {} | {} | {}",
            tally.total(),
            tally.agree,
            tally.disagree,
            tally.not_exact,
            tally.unmodeled,
            tally.undefined_flag
        );
        total.agree += tally.agree;
        total.disagree += tally.disagree;
        total.not_exact += tally.not_exact;
        total.unmodeled += tally.unmodeled;
        total.undefined_flag += tally.undefined_flag;
    }
    let _ = writeln!(
        table,
        "all | {} | {} | {} | {} | {} | {}",
        total.total(),
        total.agree,
        total.disagree,
        total.not_exact,
        total.unmodeled,
        total.undefined_flag
    );
    if let Some(path) = std::env::var_os("ZWORD_ARM32_GOLDEN_REPORT") {
        std::fs::write(path, &table).expect("report is writable");
    }
    println!("{table}");
    assert!(total.agree > 0, "no exact lift was checked");
    assert!(
        failures.is_empty(),
        "{} of {} exact lifts disagree with ARM926:\n{}",
        failures.len(),
        total.total() - total.not_exact,
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn arm32_golden_window_matches_generator() {
    // xorshift32 from seed 1, low bytes, as gen.py computes them.
    assert_eq!(window(1, 2), vec![0x21, 0x01]);
}

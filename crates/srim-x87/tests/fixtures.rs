//! Portable fixtures: these need neither the helper nor a particular OS.

use srim_x87::{protocol, round, F80};
use std::collections::BTreeMap;

fn hex(s: &str) -> u128 {
    u128::from_str_radix(s, 16).unwrap()
}

/// `op bits... => op bits... cw=...` or `=> ERROR ...`; returns bit words compared per operation.
fn replay(text: &str) -> BTreeMap<String, (usize, usize)> {
    let mut counts = BTreeMap::new();
    let mut bad = Vec::new();
    for line in text.lines() {
        let (query, expected) = line.split_once(" => ").unwrap();
        let mut q = query.split_whitespace();
        let op = q.next().unwrap();
        let args: Vec<u64> = q.map(|w| hex(w) as u64).collect();
        let want: Option<Vec<u64>> = (!expected.starts_with("ERROR")).then(|| {
            let mut f: Vec<&str> = expected.split_whitespace().collect();
            assert_eq!((f.remove(0), f.pop()), (op, Some("cw=137f/137f")));
            f.iter().map(|w| hex(w) as u64).collect()
        });
        let got = protocol::call(op, &args).ok().map(|r| r.as_slice().to_vec());
        let entry = counts.entry(op.to_string()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += want.as_ref().map_or(0, Vec::len);
        if got != want {
            bad.push(format!("{line}\n   got {got:x?}"));
        }
    }
    assert!(bad.is_empty(), "{} mismatches, first:\n{}", bad.len(), bad[..bad.len().min(5)].join("\n"));
    counts
}

#[test]
fn frozen_primitive_corpus() {
    let counts = replay(include_str!("data/primitives.txt"));
    println!("frozen corpus (requests, R8 words), 0 mismatches: {counts:?}");
    assert_eq!(counts["cosines"].0, 12_893);
    assert_eq!(counts["pow"].0, 1_000);
}

/// Replies recorded from the ARM64 helper, so other platforms check the same bits.
#[test]
fn recorded_helper_replies() {
    let counts = replay(include_str!("data/helper_golden.txt"));
    println!("recorded helper replies (requests, R8 words), 0 mismatches: {counts:?}");
    assert_eq!(counts.len(), protocol::OPERATIONS.len());
}

#[test]
fn exact_rational_oracle() {
    let reg = |s: &str| F80::from_bits(hex(s));
    let r8 = |s: &str| f64::from_bits(hex(s) as u64);
    let mut counts = BTreeMap::new();
    let mut bad = Vec::new();
    for line in include_str!("data/f80_oracle.txt").lines() {
        let (query, want) = line.split_once(" = ").unwrap();
        let q: Vec<&str> = query.split_whitespace().collect();
        let a = &q[1..];
        let got = match q[0] {
            "add" => {
                let (x, y) = (reg(a[0]), reg(a[1]));
                assert_eq!((x + y).to_bits(), (x - -y).to_bits());
                (x + y).to_bits()
            }
            "mul" => (reg(a[0]) * reg(a[1])).to_bits(),
            "div" => (reg(a[0]) / reg(a[1])).to_bits(),
            "sqrt" => reg(a[0]).sqrt().to_bits(),
            "fma" => reg(a[0]).fma_register(reg(a[1]), reg(a[2])).to_bits(),
            "r8" => reg(a[0]).to_f64().to_bits().into(),
            "r4" => reg(a[0]).to_f32().to_bits().into(),
            "py.add" => round::add(r8(a[0]), r8(a[1])).to_bits().into(),
            "py.sub" => round::sub(r8(a[0]), r8(a[1])).to_bits().into(),
            "py.mul" => round::mul(r8(a[0]), r8(a[1])).to_bits().into(),
            "py.div" => round::div(r8(a[0]), r8(a[1])).to_bits().into(),
            "py.sqrt" => round::sqrt(r8(a[0])).to_bits().into(),
            "py.sum_squares" => round::sum_squares(r8(a[0]), r8(a[1])).to_bits().into(),
            "py.round_p64" => {
                let v = round::round_p64(false, hex(a[0]), hex(a[1]), a[2].parse().unwrap());
                v.unwrap().to_bits().into()
            }
            op => panic!("unknown oracle operation {op}"),
        };
        *counts.entry(q[0]).or_insert(0usize) += 1;
        if got != hex(want) {
            bad.push(format!("{line}\n   got {got:x}"));
        }
    }
    println!("exact oracle, 0 mismatches: {counts:?}");
    assert!(bad.is_empty(), "{} mismatches, first:\n{}", bad.len(), bad[..bad.len().min(8)].join("\n"));
}

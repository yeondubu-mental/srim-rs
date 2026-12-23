//! Live comparison with the native ARM64 helper: every operation, raw `u64` equality.
//!
//! `SRIM_X87_HELPER` selects the executable; the default is the one in `~/Documents/srim-py`.
//! `SRIM_X87_CASES` sets the requests per operation (default 20000).
//! `SRIM_X87_RECORD` writes a sample of the replies for `fixtures.rs`.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#![allow(clippy::approx_constant)]

use srim_x87::{protocol, X87Error};
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// Significand with frequent long runs of zeros and ones.
    fn fraction(&mut self) -> u64 {
        let f = self.next() >> 12;
        let n = self.below(52);
        match self.below(6) {
            0 => f >> n << n,
            1 => f | ((1 << n) - 1),
            2 => f >> n,
            _ => f,
        }
    }
    /// Magnitude between 2^lo and 2^(hi + 1).
    fn scaled(&mut self, lo: i64, hi: i64) -> f64 {
        let e = lo + self.below((hi - lo + 1) as u64) as i64;
        f64::from_bits(((e + 1023) as u64) << 52 | self.fraction())
    }
    fn sign(&mut self, v: f64) -> f64 {
        if self.next() & 1 == 0 { v } else { -v }
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / 9007199254740992.0
    }
    /// Any bit pattern, weighted towards edges; `special` admits infinities and NaN.
    fn any(&mut self, special: bool) -> f64 {
        let v = match self.below(8) {
            0 => EDGES[self.below(EDGES.len() as u64) as usize],
            1 => f64::from_bits(self.next() >> (12 + self.below(52))),
            2 => f64::from_bits(self.next()),
            3 => self.scaled(-1022, 1023),
            4 => self.below(4096) as f64 / 8.0,
            _ => self.scaled(-20, 20),
        };
        let v = self.sign(v);
        if v.is_finite() {
            return v;
        }
        if special { v } else { self.scaled(-3, 3) }
    }
}

const EDGES: [f64; 34] = [
    0.0, 1.0, 2.0, 0.5, 10.0, 999.0, 1024.0, 1025.0, 1075.0, 1076.0, 0.001, 0.1, 1.0 / 3.0,
    f64::MAX, f64::MIN_POSITIVE, f64::EPSILON, f64::INFINITY, f64::NAN,
    f64::from_bits(1), f64::from_bits(2), f64::from_bits(0x000f_ffff_ffff_ffff),
    f64::from_bits(0x7ff0_0000_0000_0001), f64::from_bits(0x7ffc_1234_5678_9abc),
    f64::from_bits(0x3fef_ffff_ffff_ffff), f64::from_bits(0x3ff0_0000_0000_0001),
    std::f64::consts::PI, std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_4,
    std::f64::consts::SQRT_2, 709.782712893384, 745.1332191019412, 9223372036854775808.0,
    9223372036854774784.0, 4503599627370496.0,
];

/// One request; three quarters come from the operation's useful range.
fn operands(op: &str, count: usize, r: &mut Rng) -> Vec<f64> {
    if r.below(4) == 0 {
        // Unrestricted patterns exercise the domain and overflow errors.
        let special = r.below(4) == 0;
        return (0..count)
            .map(|i| match (op, i) {
                ("loss" | "lossv", 4) if r.below(8) != 0 => (r.below(1001)) as f64,
                ("loss" | "lossv", 12 | 13) if r.below(8) != 0 => r.below(2) as f64,
                _ => r.any(special),
            })
            .collect();
    }
    match op {
        "add" | "sub" => {
            let a = r.any(false);
            let e = (a.to_bits() >> 52 & 0x7ff) as i64 - 1023;
            let gap = [0, 1, 52, 53, 54, 64, 65, r.below(70) as i64][r.below(8) as usize];
            let b = r.scaled((e - gap).clamp(-1022, 1023), (e - gap).clamp(-1022, 1023));
            let b = r.sign(b);
            if r.next() & 1 == 0 { vec![a, b] } else { vec![b, a] }
        }
        "mul" | "div" => {
            let a = r.scaled(-540, 540);
            let b = r.scaled(-540, 540);
            vec![r.sign(a), r.sign(b)]
        }
        "sin" | "cos" => {
            let v = match r.below(4) {
                0 => r.unit() * 10.0,
                1 => r.scaled(-1074 + 52, 64),
                2 => {
                    // Neighbours of multiples of pi/4.
                    let v = r.below(1 << 20) as f64 * std::f64::consts::FRAC_PI_4;
                    f64::from_bits(v.to_bits().wrapping_add(r.below(5)))
                }
                _ => r.scaled(-8, 12),
            };
            vec![r.sign(v)]
        }
        "atan2" => {
            let y = r.scaled(-30, 30);
            let x = match r.below(4) {
                0 => y * [1.0, 0.5, 2.0, 0.125, 4.0][r.below(5) as usize],
                1 => 1.0,
                _ => r.scaled(-30, 30),
            };
            vec![r.sign(y), r.sign(x)]
        }
        "sqrt" => vec![match r.below(3) {
            0 => {
                // Next to squares of 54-bit midpoints.
                let v = r.scaled(-500, 500);
                f64::from_bits((v * v).to_bits().wrapping_add(r.below(3)))
            }
            1 => f64::from_bits(r.next() >> 12),
            _ => r.scaled(-1022, 1023),
        }],
        "ln" | "log10vb" => vec![match r.below(3) {
            0 => f64::from_bits(1f64.to_bits().wrapping_add(r.below(1 << 30)).wrapping_sub(1 << 29)),
            1 => r.scaled(-1022, 1023),
            _ => r.scaled(-10, 30),
        }],
        "lnquot" => vec![r.scaled(-40, 40), if r.next() & 1 == 0 { 999.0 } else { r.scaled(-9, 9) }],
        "exp" => {
            let v = match r.below(4) {
                0 => r.scaled(-60, 10),
                1 => 700.0 + r.unit() * 20.0,
                2 => 700.0 + r.unit() * 60.0,
                _ => r.scaled(-6, 6),
            };
            vec![r.sign(v)]
        }
        "pow" | "powchain" => {
            let base = match r.below(4) {
                0 => r.scaled(-1022, 1023),
                1 => 1.0 + (r.unit() - 0.5) * 1e-6,
                _ => r.scaled(-12, 12),
            };
            let e = match r.below(4) {
                0 => r.below(1000) as f64,
                1 => 2.0,
                2 => r.unit() * 1100.0 / base.log2().abs().max(1e-3),
                _ => r.scaled(-6, 3),
            };
            let mut v = vec![base, r.sign(e)];
            if op == "powchain" {
                v.extend([r.scaled(-20, 20), r.scaled(-20, 20)]);
            }
            v
        }
        "scaled_difference" => {
            let a = r.scaled(-20, 20);
            vec![a, a * (1.0 + r.unit() * 0.1), r.scaled(-20, 20)]
        }
        "flight" => vec![
            r.scaled(-4, 30), r.scaled(-20, 0), r.unit() + 1e-9, r.scaled(-6, 0), r.scaled(-6, 0),
            3.1415926,
        ],
        "impact" => vec![r.unit(), 3.1415926, r.scaled(-10, 20), r.scaled(-6, 0)],
        "position" => {
            let mut v: Vec<f64> = (0..3).map(|_| (r.unit() - 0.5) * 1e6).collect();
            v.push(r.scaled(-10, 20));
            v.extend((0..3).map(|_| r.unit() * 2.0 - 1.0));
            v
        }
        "axis" => {
            let e0 = r.scaled(-6, 22);
            vec![e0, e0 * 1000.0 * r.unit()]
        }
        "bin" => vec![r.scaled(-12, 34), r.scaled(-9, -4)],
        "loss" | "lossv" => {
            let xl = r.scaled(0, 25);
            let xl1 = xl * (1.0 + 0.001 + r.unit() * 0.02);
            let s0 = r.scaled(-6, 8);
            let p754 = r.scaled(-20, 0);
            vec![
                xl + (xl1 - xl) * r.unit(), r.scaled(-4, 12), 1.0 + r.unit() * 250.0,
                r.unit() * 0.02 + 1e-4, (1 + r.below(999)) as f64, s0,
                s0 * (0.98 + r.unit() * 0.04), xl, xl1, p754, xl * p754 * r.unit() * 2.0, r.unit(),
                r.below(2) as f64, r.below(2) as f64,
            ]
        }
        "magic" => {
            let ep = r.scaled(-20, -2);
            let eps = r.scaled(-12, 8);
            let au = r.scaled(-5, -1);
            let b = if r.below(16) == 0 { 0.0 } else { r.unit() * 30.0 * r.unit() };
            vec![eps / ep, au * b, ep, au, r.scaled(-6, 6), r.unit(), r.unit()]
        }
        "cosines" | "cosines4" => {
            let (cx, turn) = (r.unit() * 2.0 - 1.0, r.unit() * 6.283185307179586);
            let sa = (1.0 - cx * cx).sqrt();
            let mut v = vec![cx, sa * turn.cos(), sa * turn.sin(), sa];
            if r.below(16) == 0 {
                let c = r.sign(1.0);
                v = vec![c, 0.0, 0.0, 0.0];
            }
            v.extend([r.unit() * 6.283185307179586, r.unit() * 3.141592653589793]);
            v
        }
        _ => panic!("no generator for {op}"),
    }
}

/// The helper, or `None` with a warning if this machine has no copy.
fn helper_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SRIM_X87_HELPER").map(PathBuf::from) {
        assert!(path.is_file(), "SRIM_X87_HELPER: no file {path:?}");
        return Some(path);
    }
    let path = PathBuf::from(std::env::var_os("HOME")?).join("Documents/srim-py/srim/_native/x87_math");
    if !path.is_file() {
        eprintln!("WARNING: no native helper at {path:?}, nothing tested; set SRIM_X87_HELPER");
        return None;
    }
    Some(path)
}

/// Feed all requests through one helper process and return its reply lines.
fn ask(helper: &Path, requests: String) -> Vec<String> {
    let mut child = Command::new(helper)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start helper");
    let mut input = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        input.write_all(requests.as_bytes()).unwrap();
        input.write_all(b"quit\n").unwrap();
    });
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map(|l| l.unwrap());
    assert_eq!(lines.next().as_deref(), Some("READY cw=137f"));
    let replies = lines.collect();
    writer.join().unwrap();
    assert!(child.wait().unwrap().success());
    replies
}

#[test]
fn every_operation_matches_native_helper() {
    let Some(helper) = helper_path() else { return };
    let env = |k: &str, d: usize| std::env::var(k).map_or(d, |v| v.parse().unwrap());
    let cases = env("SRIM_X87_CASES", 20_000);
    let seed = env("SRIM_X87_SEED", 0x5352_494d);
    let mut record = String::new();
    let mut failures = Vec::new();
    let (mut total, mut total_words, mut total_errors) = (0, 0, 0);
    println!("{:<18}{:>9}{:>11}{:>9}  mismatches", "operation", "requests", "R8 words", "errors");
    for (n, &(op, count)) in protocol::OPERATIONS.iter().enumerate() {
        let mut rng = Rng(seed as u64 ^ (n as u64) << 40);
        let mut inputs: Vec<Vec<u64>> = Vec::new();
        // All edge pairs for the scalar operations.
        if count <= 2 {
            let edges = || EDGES.iter().flat_map(|&e| [e, -e]);
            for a in edges() {
                if count == 1 {
                    inputs.push(vec![a.to_bits()]);
                } else {
                    inputs.extend(edges().map(|b| vec![a.to_bits(), b.to_bits()]));
                }
            }
        }
        inputs.extend(
            (0..cases).map(|_| operands(op, count, &mut rng).iter().map(|v| v.to_bits()).collect()),
        );
        let mut requests = String::new();
        for input in &inputs {
            requests.push_str(op);
            for b in input {
                write!(requests, " {b:016x}").unwrap();
            }
            requests.push('\n');
        }
        let replies = ask(&helper, requests.clone());
        assert_eq!(replies.len(), inputs.len(), "{op}: lost replies");
        let (mut words, mut errors, mut bad) = (0, 0, 0);
        for ((input, reply), request) in inputs.iter().zip(&replies).zip(requests.lines()) {
            let got = protocol::call(op, input);
            let same = if reply.starts_with("ERROR") {
                errors += 1;
                got.is_err()
            } else {
                let mut f: Vec<&str> = reply.split_whitespace().collect();
                assert_eq!((f.remove(0), f.pop()), (op, Some("cw=137f/137f")), "{reply}");
                words += f.len();
                let want: Vec<u64> = f.iter().map(|w| u64::from_str_radix(w, 16).unwrap()).collect();
                got.as_ref().is_ok_and(|g| g.as_slice() == want)
            };
            if !same {
                bad += 1;
                if bad <= 3 {
                    failures.push(format!("{request}\n  helper {reply}\n  rust   {got:x?}"));
                }
            }
        }
        for i in 0..240 {
            let i = i * inputs.len() / 240;
            let reply = if replies[i].starts_with("ERROR") { "ERROR" } else { &replies[i] };
            writeln!(record, "{} => {reply}", requests.lines().nth(i).unwrap()).unwrap();
        }
        println!("{op:<18}{:>9}{words:>11}{errors:>9}  {bad}", inputs.len());
        total += inputs.len();
        total_words += words;
        total_errors += errors;
    }
    println!("{:<18}{total:>9}{total_words:>11}{total_errors:>9}", "total");
    assert!(failures.is_empty(), "mismatches:\n{}", failures.join("\n"));
    assert!(total >= 50_000);
    if let Some(path) = std::env::var_os("SRIM_X87_RECORD") {
        std::fs::write(path, record).unwrap();
    }
}

#[test]
fn exp_overflow_is_typed_where_the_helper_reports_an_error() {
    let Some(helper) = helper_path() else { return };
    // Walk the overflow threshold one ulp at a time.
    let edge = 709.782712893384f64.to_bits();
    let inputs: Vec<u64> = (edge - 2000..edge + 2000).chain([1e3f64, 1e308].map(f64::to_bits)).collect();
    let replies = ask(&helper, inputs.iter().map(|b| format!("exp {b:016x}\n")).collect());
    let mut overflows = 0;
    for (&b, reply) in inputs.iter().zip(&replies) {
        let got = srim_x87::helper::exp(f64::from_bits(b));
        if reply.starts_with("ERROR") {
            assert_eq!(got, Err(X87Error::Overflow));
            overflows += 1;
        } else {
            assert_eq!(format!("exp {:016x} cw=137f/137f", got.unwrap().to_bits()), *reply);
        }
    }
    assert!(overflows > 2 && overflows < inputs.len());
    println!("exp threshold: {} requests, {overflows} overflows, 0 mismatches", inputs.len());
}

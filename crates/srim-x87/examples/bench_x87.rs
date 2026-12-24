//! Throughput of the direct calls against the native helper over its pipe.
//!
//! `cargo run -p srim-x87 --release --example bench_x87`
#![allow(clippy::approx_constant)]

use srim_x87::{protocol, raw};
use std::hint::black_box;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

const N: usize = 4096;

/// Median of seven runs, in operations per second.
fn rate(mut run: impl FnMut(usize)) -> f64 {
    let mut passes = 1;
    loop {
        let t = Instant::now();
        (0..passes).for_each(|_| (0..N).for_each(&mut run));
        if t.elapsed().as_millis() >= 60 {
            break;
        }
        passes *= 2;
    }
    let mut rates: Vec<f64> = (0..7)
        .map(|_| {
            let t = Instant::now();
            (0..passes).for_each(|_| (0..N).for_each(&mut run));
            (passes * N) as f64 / t.elapsed().as_secs_f64()
        })
        .collect();
    rates.sort_by(f64::total_cmp);
    rates[3]
}

fn main() {
    let mut state = 7u64;
    let mut unit = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 11) as f64 / 9007199254740992.0
    };
    let path = std::env::var("SRIM_X87_HELPER").unwrap_or_else(|_| {
        format!("{}/Documents/srim-py/srim/_native/x87_math", std::env::var("HOME").unwrap())
    });
    let mut child = Command::new(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| eprintln!("no helper ({e}); direct rates only"))
        .ok();
    let mut pipe = child.as_mut().map(|c| {
        let mut out = BufReader::new(c.stdout.take().unwrap());
        out.read_line(&mut String::new()).unwrap();
        (c.stdin.take().unwrap(), out)
    });
    println!("{:<10}{:>14}{:>10}{:>16}{:>10}", "operation", "direct op/s", "ns/op", "helper op/s", "ratio");
    for op in ["add", "mul", "div", "sqrt", "exp", "ln", "pow", "sin", "cos", "atan2", "cosines", "loss", "magic"] {
        let v: Vec<[f64; 14]> = (0..N)
            .map(|_| {
                let mut a = [0.0; 14];
                match op {
                    "cosines" => {
                        let c = unit() * 2.0 - 1.0;
                        let s = (1.0 - c * c).sqrt();
                        a[..6].copy_from_slice(&[c, s * 0.6, s * 0.8, s, unit() * 6.28, unit() * 3.14]);
                    }
                    "loss" => {
                        let e = 1e3 + unit() * 1e6;
                        a = [e, 10.0, 28.0, 0.01, 500.0, 5.0, 5.1, e * 0.99, e * 1.01, 1e-3, e * 2e-3 * unit(), unit(), 1.0, 0.0];
                    }
                    "magic" => a[..7].copy_from_slice(&[1e3 + unit() * 1e5, unit() * 2.0, 1e-5, 0.1, 1.0, 1.0, unit()]),
                    "exp" => a[0] = unit() * 40.0 - 20.0,
                    _ => a[..2].copy_from_slice(&[unit() * 100.0 + 1e-3, unit() * 4.0 + 1e-3]),
                }
                a
            })
            .collect();
        let count = protocol::OPERATIONS.iter().find(|o| o.0 == op).unwrap().1;
        macro_rules! direct {
            ($f:expr) => {
                rate(|i| {
                    let a = black_box(&v[i]);
                    #[allow(clippy::redundant_closure_call)]
                    black_box($f(a));
                })
            };
        }
        let fast = match op {
            "add" => direct!(|a: &[f64; 14]| raw::add(a[0], a[1])),
            "mul" => direct!(|a: &[f64; 14]| raw::mul(a[0], a[1])),
            "div" => direct!(|a: &[f64; 14]| raw::div(a[0], a[1])),
            "sqrt" => direct!(|a: &[f64; 14]| raw::sqrt(a[0])),
            "exp" => direct!(|a: &[f64; 14]| raw::exp(a[0])),
            "ln" => direct!(|a: &[f64; 14]| raw::ln(a[0])),
            "pow" => direct!(|a: &[f64; 14]| raw::pow(a[0], a[1])),
            "sin" => direct!(|a: &[f64; 14]| raw::sin(a[0])),
            "cos" => direct!(|a: &[f64; 14]| raw::cos(a[0])),
            "atan2" => direct!(|a: &[f64; 14]| raw::atan2(a[0], a[1])),
            // Compound operations include the bit-pattern dispatch.
            _ => {
                let bits: Vec<Vec<u64>> =
                    v.iter().map(|a| a[..count].iter().map(|x| x.to_bits()).collect()).collect();
                rate(|i| {
                    black_box(protocol::call(op, black_box(&bits[i])).expect("valid input"));
                })
            }
        };
        let slow = pipe.as_mut().map(|(input, output)| {
            let lines: Vec<String> = v
                .iter()
                .map(|a| {
                    let hex: Vec<String> =
                        a[..count].iter().map(|x| format!("{:016x}", x.to_bits())).collect();
                    format!("{op} {}\n", hex.join(" "))
                })
                .collect();
            let mut reply = String::new();
            // One request per round trip, as `x87_math.py` does.
            rate(|i| {
                input.write_all(lines[i].as_bytes()).unwrap();
                reply.clear();
                output.read_line(&mut reply).unwrap();
            })
        });
        let (s, q) = slow.map_or(("-".into(), "-".into()), |s| (format!("{s:.0}"), format!("{:.0}x", fast / s)));
        println!("{op:<10}{fast:>14.0}{:>10.1}{s:>16}{q:>10}", 1e9 / fast);
    }
    drop(pipe);
    if let Some(mut c) = child {
        c.wait().unwrap();
    }
}

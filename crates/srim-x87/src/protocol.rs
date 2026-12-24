//! Name-based dispatch with the helper's operation names and raw R8 bit patterns.

use crate::error::{Result, X87Error};
use crate::{helper, raw};

/// Every operation name the helper accepts, with its operand count.
pub const OPERATIONS: [(&str, usize); 25] = [
    ("add", 2), ("sub", 2), ("mul", 2), ("div", 2), ("sqrt", 1), ("ln", 1), ("sin", 1),
    ("cos", 1), ("atan2", 2), ("pow", 2), ("exp", 1), ("lnquot", 2), ("log10vb", 1),
    ("powchain", 4), ("scaled_difference", 3), ("flight", 6), ("impact", 4), ("position", 7),
    ("axis", 2), ("bin", 2), ("loss", 14), ("lossv", 14), ("magic", 7), ("cosines", 6),
    ("cosines4", 6),
];

/// Up to seven R8 results as raw bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    bits: [u64; 7],
    len: usize,
}

impl Reply {
    fn new(values: &[f64]) -> Reply {
        let mut bits = [0; 7];
        for (b, v) in bits.iter_mut().zip(values) {
            *b = v.to_bits();
        }
        Reply { bits, len: values.len() }
    }

    pub fn as_slice(&self) -> &[u64] {
        &self.bits[..self.len]
    }
}

fn array<const N: usize>(v: &[f64]) -> [f64; N] {
    core::array::from_fn(|i| v[i])
}

/// Run one request. An unknown name or a wrong operand count is [`X87Error::Domain`].
pub fn call(operation: &str, operands: &[u64]) -> Result<Reply> {
    let known = OPERATIONS.iter().any(|&(n, count)| n == operation && count == operands.len());
    if !known {
        return Err(X87Error::Domain);
    }
    let mut buffer = [0.0; 14];
    for (v, &b) in buffer.iter_mut().zip(operands) {
        *v = f64::from_bits(b);
    }
    let v = &buffer;
    let one = |x: f64| Ok(Reply::new(&[x]));
    match operation {
        "add" => one(raw::add(v[0], v[1])),
        "sub" => one(raw::sub(v[0], v[1])),
        "mul" => one(raw::mul(v[0], v[1])),
        "div" => one(raw::div(v[0], v[1])),
        "sqrt" => one(raw::sqrt(v[0])),
        "ln" => one(raw::ln(v[0])),
        "sin" => one(raw::sin(v[0])),
        "cos" => one(raw::cos(v[0])),
        "atan2" => one(raw::atan2(v[0], v[1])),
        "pow" => one(helper::pow(v[0], v[1])?),
        "exp" => one(helper::exp(v[0])?),
        "lnquot" => one(helper::lnquot(v[0], v[1])?),
        "log10vb" => one(helper::log10vb(v[0])?),
        "powchain" => one(helper::powchain(v[0], v[1], v[2], v[3])?),
        "scaled_difference" => one(helper::scaled_difference(v[0], v[1], v[2])?),
        "flight" => Ok(Reply::new(&helper::flight(array(v))?)),
        "impact" => one(helper::impact(v[0], v[1], v[2], v[3])?),
        "position" => Ok(Reply::new(&helper::position(array(v), v[3], array(&v[4..]))?)),
        "axis" => {
            let a = helper::axis(v[0], v[1])?;
            Ok(Reply::new(&[a.step, f64::from(a.index), a.xl, a.xl1, a.es]))
        }
        "bin" => one(f64::from(helper::bin(v[0], v[1])?)),
        "loss" | "lossv" => {
            if !v.iter().all(|x| x.is_finite()) {
                return Err(X87Error::NonFiniteOperand);
            }
            let flag = |x: f64| match x {
                0.0 => Ok(false),
                1.0 => Ok(true),
                _ => Err(X87Error::Domain),
            };
            if !(1.0..=999.0).contains(&v[4]) || raw::floor(v[4]) != v[4] {
                return Err(X87Error::Domain);
            }
            let r = helper::loss(&helper::LossInput {
                energy: v[0],
                length: v[1],
                mass: v[2],
                step: v[3],
                index: v[4] as i32,
                s0: v[5],
                s1: v[6],
                xl: v[7],
                xl1: v[8],
                p754: v[9],
                p758: v[10],
                random: v[11],
                mass_is_single: flag(v[12])?,
                energy_is_single: false,
                relativistic_no_sqrt: flag(v[13])?,
            })?;
            let all = [r.energy_loss, r.deviation, f64::from(u8::from(r.capped))];
            Ok(Reply::new(&all[..if operation == "loss" { 2 } else { 3 }]))
        }
        "magic" => {
            let c = helper::magic(v[0], v[1], v[2], v[3], v[4], v[5], v[6])?;
            Ok(Reply::new(&[
                c.transfer, c.psi, c.phi, c.psi_recoil, c.phi_recoil, c.sin2_half, c.cos_theta,
            ]))
        }
        "cosines" => Ok(Reply::new(&helper::cosines(array(v))?)),
        "cosines4" => Ok(Reply::new(&helper::cosines4(array(v))?)),
        _ => Err(X87Error::Domain),
    }
}

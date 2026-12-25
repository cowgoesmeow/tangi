//! Small typed expression grammar with a Rust interpreter independent of emission.
//! Keep all arithmetic integral and bounded, so JS and Rust have identical domains.
//! Replay either gate suite with FLOE_ROBUSTNESS_SEED=<u64>.
#[derive(Debug)]
enum Expr {
    Number(i64),
    Add(Box<Self>, Box<Self>),
    Subtract(Box<Self>, Box<Self>),
    Scale(Box<Self>, i64),
    Identity(Box<Self>),
    Apply(Box<Self>, i64),
    Option(bool, Box<Self>, Box<Self>),
    Result(bool, Box<Self>, Box<Self>),
}

impl Expr {
    fn evaluate(&self) -> i64 {
        match self {
            Self::Number(n) => *n,
            Self::Add(a, b) => a.evaluate() + b.evaluate(),
            Self::Subtract(a, b) => a.evaluate() - b.evaluate(),
            Self::Scale(a, n) => a.evaluate() * n,
            Self::Identity(a) => a.evaluate(),
            Self::Apply(a, n) => a.evaluate() + n,
            Self::Option(present, a, b) | Self::Result(present, a, b) => {
                if *present {
                    a.evaluate()
                } else {
                    b.evaluate()
                }
            }
        }
    }

    fn source(&self) -> String {
        match self {
            Self::Number(n) => format!("({n})"),
            Self::Add(a, b) => format!("({} + {})", a.source(), b.source()),
            Self::Subtract(a, b) => format!("({} - {})", a.source(), b.source()),
            Self::Scale(a, n) => format!("({} * ({n}))", a.source()),
            Self::Identity(a) => format!("identity({})", a.source()),
            Self::Apply(a, n) => format!("apply({}, (value) -> value + ({n}))", a.source()),
            Self::Option(present, a, b) => format!(
                "(match optionInput({}, {}) {{ Some(value) -> value, None -> {} }})",
                present,
                a.source(),
                b.source()
            ),
            Self::Result(ok, a, b) => format!(
                "(match resultInput({}, {}, {}) {{ Ok(value) -> value, Err(error) -> error }})",
                ok,
                a.source(),
                b.source()
            ),
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // Upper bits avoid the short low-bit cycles of a linear congruential PRNG.
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
        n ^ (n >> 31)
    }

    fn expression(&mut self, depth: usize, production: u64) -> Expr {
        if depth == 0 {
            return Expr::Number((self.next() % 41) as i64 - 20);
        }
        let child = |rng: &mut Self| {
            let production = rng.next();
            Box::new(rng.expression(depth - 1, production))
        };
        match production % 8 {
            0 => Expr::Number((self.next() % 41) as i64 - 20),
            1 => Expr::Add(child(self), child(self)),
            2 => Expr::Subtract(child(self), child(self)),
            3 => Expr::Scale(child(self), (self.next() % 5) as i64 - 2),
            4 => Expr::Identity(child(self)),
            5 => Expr::Apply(child(self), (self.next() % 17) as i64 - 8),
            6 => Expr::Option(self.next() & 1 == 0, child(self), child(self)),
            _ => Expr::Result(self.next() & 1 == 0, child(self), child(self)),
        }
    }
}

pub fn seeds() -> Vec<u64> {
    match std::env::var("FLOE_ROBUSTNESS_SEED") {
        Ok(seed) => vec![seed.parse().expect("FLOE_ROBUSTNESS_SEED must be a u64")],
        Err(std::env::VarError::NotPresent) => vec![0, 1, 0x5eed, u64::MAX],
        Err(error) => panic!("invalid seed: {error}"),
    }
}

pub const PRELUDE: &str = "
let identity<T>(x: T) -> T = { x }
let apply<T, U>(x: T, f: (T) -> U) -> U = { f(x) }
let optionInput(present: boolean, value: number) -> Option<number> = {
    match present { true -> Some(value), false -> None }
}
let resultInput(ok: boolean, value: number, error: number) -> Result<number, number> = {
    match ok { true -> Ok(value), false -> Err(error) }
}
";

pub fn cases(seed: u64) -> Vec<(String, i64)> {
    let mut rng = Rng(seed);
    // Every production is visited at the root, not merely sampled. Descendants,
    // operands, branch choices and depth vary reproducibly with the seed.
    (0..24)
        .map(|case| {
            let depth = (rng.next() % 4 + 1) as usize;
            let expression = rng.expression(depth, case);
            (expression.source(), expression.evaluate())
        })
        .collect()
}

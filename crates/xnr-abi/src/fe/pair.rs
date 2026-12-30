//! 2 つの倍精度の和で表す数（約 106 ビット）。
//!
//! ホストの数学関数は機種で結果が変わるので、四則と平方根だけを使う。

/// 2 つの数の和で表した値。後の数は前の数の最後の桁より小さい。
#[derive(Debug, Clone, Copy)]
pub struct Pair(pub f64, pub f64);

pub fn sum(a: f64, b: f64) -> Pair {
    let total = a + b;
    let part = total - a;
    Pair(total, (a - (total - part)) + (b - part))
}

pub fn product(a: f64, b: f64) -> Pair {
    let halves = |x: f64| {
        let far = x * 134_217_729.0;
        let high = far - (far - x);
        (high, x - high)
    };
    let (total, (ah, al), (bh, bl)) = (a * b, halves(a), halves(b));
    Pair(total, ((ah * bh - total) + ah * bl + al * bh) + al * bl)
}

pub fn add(a: Pair, b: Pair) -> Pair {
    let (high, low) = (sum(a.0, b.0), sum(a.1, b.1));
    let middle = sum(high.0, high.1 + low.0);
    sum(middle.0, middle.1 + low.1)
}

pub fn multiply(a: Pair, b: Pair) -> Pair {
    let high = product(a.0, b.0);
    sum(high.0, high.1 + (a.0 * b.1 + a.1 * b.0))
}

pub fn divide(a: Pair, by: f64) -> Pair {
    let first = a.0 / by;
    let back = product(first, by);
    let left = ((a.0 - back.0) - back.1) + a.1;
    sum(first, left / by)
}

/// 初項 `term` から、符号を変えながら続くべき級数。
pub fn series(mut term: Pair, square: Pair, first: u32) -> Pair {
    let mut total = term;
    for step in (first..first + 28).step_by(2) {
        term = divide(multiply(term, square), -f64::from(step * (step + 1)));
        total = add(total, term);
    }
    total
}

pub fn negate(a: Pair) -> Pair {
    Pair(-a.0, -a.1)
}

/// 対どうしの割り算。
pub fn quotient(a: Pair, b: Pair) -> Pair {
    let first = a.0 / b.0;
    let left = add(a, negate(multiply(b, Pair(first, 0.0))));
    let second = left.0 / b.0;
    let left = add(left, negate(multiply(b, Pair(second, 0.0))));
    add(sum(first, second), Pair(left.0 / b.0, 0.0))
}

pub fn root(a: Pair) -> Pair {
    if a.0 == 0.0 {
        return a;
    }
    let first = a.0.sqrt();
    let left = add(a, negate(product(first, first)));
    sum(first, left.0 / (2.0 * first))
}

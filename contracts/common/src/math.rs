//! Checked fixed-point and constant-product math for the Cascade protocol.
//!
//! All token amounts are `U256`; every product is computed through a `U512`
//! intermediate so nothing truncates early. WAD (1e18) and RAY (1e27) are the
//! canonical fixed-point scales for rates and indices. Every function is
//! checked: overflow and division by zero surface as `None`, never as a panic
//! or a silently wrong value.
use odra::casper_types::{U256, U512};

/// 1e18 fixed-point scale (WAD) for interest/exchange rates.
pub const WAD: u128 = 1_000_000_000_000_000_000;
/// 1e27 fixed-point scale (RAY) for high-precision indices.
pub const RAY: u128 = 1_000_000_000_000_000_000_000_000_000;
/// Basis-point denominator (100% = 10_000 bps) for fee math.
pub const BPS_DENOMINATOR: u64 = 10_000;

/// WAD (1e18) as a `U256`.
#[inline]
pub fn wad() -> U256 {
    U256::from(WAD)
}

/// RAY (1e27) as a `U256`.
#[inline]
pub fn ray() -> U256 {
    U256::from(RAY)
}

/// Widen a `U256` to `U512` (casper-types has no `From<U256>` for `U512`,
/// so we go through a big-endian byte buffer).
#[inline]
fn widen(x: U256) -> U512 {
    let mut buf = [0u8; 32];
    x.to_big_endian(&mut buf);
    U512::from_big_endian(&buf)
}

/// Narrow a `U512` back to `U256`, returning `None` if it does not fit.
#[inline]
fn narrow(x: U512) -> Option<U256> {
    let mut buf = [0u8; 64];
    x.to_big_endian(&mut buf);
    // The high 256 bits must be zero to fit in a U256.
    if buf[..32].iter().any(|&b| b != 0) {
        return None;
    }
    Some(U256::from_big_endian(&buf[32..]))
}

/// Checked `a * b / denom`, computed in `U512` to avoid intermediate overflow.
/// Returns `None` on division by zero or if the quotient exceeds `U256::MAX`.
pub fn mul_div(a: U256, b: U256, denom: U256) -> Option<U256> {
    if denom.is_zero() {
        return None;
    }
    let prod = widen(a).checked_mul(widen(b))?;
    narrow(prod / widen(denom))
}

/// Checked `ceil(a * b / denom)`, computed in `U512`.
/// Returns `None` on division by zero or if the (rounded-up) quotient exceeds
/// `U256::MAX`.
pub fn mul_div_up(a: U256, b: U256, denom: U256) -> Option<U256> {
    if denom.is_zero() {
        return None;
    }
    let prod = widen(a).checked_mul(widen(b))?;
    let (quot, rem) = prod.div_mod(widen(denom));
    let rounded = if rem.is_zero() {
        quot
    } else {
        // Cannot overflow U512: quot < 2^512 / denom and denom >= 2 here
        // (rem != 0 rules out denom == 1), so quot + 1 fits.
        quot + U512::one()
    };
    narrow(rounded)
}

/// Full-width product `a * b` computed in `U512` (cannot overflow).
///
/// Centralizes the `U256`→`U512` conversion for invariant comparisons such as
/// the constant-product `k = reserve0 * reserve1`.
#[inline]
pub fn full_mul(a: U256, b: U256) -> U512 {
    widen(a) * widen(b)
}

/// Integer square root: `floor(sqrt(x))`, via the Babylonian (Newton) method.
///
/// Terminates for every `U256` input, including `U256::MAX`
/// (result `2^128 - 1`). No intermediate overflow: for any iterate
/// `y >= sqrt(x)` we have `x / y <= y`, so `x / y + y <= 2y` stays in range.
pub fn sqrt(x: U256) -> U256 {
    if x.is_zero() {
        return x;
    }
    if x < U256::from(4u64) {
        // floor(sqrt(1)) = floor(sqrt(2)) = floor(sqrt(3)) = 1; the Newton
        // loop below does not converge to the floor for these inputs.
        return U256::one();
    }
    // Initial guess x/2 + 1 is always >= sqrt(x) for x >= 4.
    let mut z = x;
    let mut y = (x >> 1) + U256::one();
    while y < z {
        z = y;
        y = (x / y + y) >> 1;
    }
    z
}

/// WAD fixed-point multiply: `floor(a * b / 1e18)`.
#[inline]
pub fn wmul(a: U256, b: U256) -> Option<U256> {
    mul_div(a, b, wad())
}

/// WAD fixed-point divide: `floor(a * 1e18 / b)`. `None` if `b == 0`.
#[inline]
pub fn wdiv(a: U256, b: U256) -> Option<U256> {
    mul_div(a, wad(), b)
}

/// RAY fixed-point multiply: `floor(a * b / 1e27)`.
#[inline]
pub fn rmul(a: U256, b: U256) -> Option<U256> {
    mul_div(a, b, ray())
}

/// RAY fixed-point divide: `floor(a * 1e27 / b)`. `None` if `b == 0`.
#[inline]
pub fn rdiv(a: U256, b: U256) -> Option<U256> {
    mul_div(a, ray(), b)
}

/// Constant-product swap output with a basis-point fee on the input
/// (UniswapV2 `getAmountOut` generalized to `fee_bps`):
///
/// `out = (in * (10000 - fee_bps) * r_out) / (r_in * 10000 + in * (10000 - fee_bps))`
///
/// The whole expression is evaluated in `U512` with no early truncation, which
/// keeps `k = r_in * r_out` non-decreasing after the swap.
///
/// Returns `Some(0)` for a zero input, `None` for `fee_bps > 10000`, an empty
/// reserve, or a product overflowing `U512`.
pub fn get_amount_out(
    amount_in: U256,
    reserve_in: U256,
    reserve_out: U256,
    fee_bps: u16,
) -> Option<U256> {
    if u64::from(fee_bps) > BPS_DENOMINATOR {
        return None;
    }
    if reserve_in.is_zero() || reserve_out.is_zero() {
        return None;
    }
    if amount_in.is_zero() {
        return Some(U256::zero());
    }
    let fee_adjusted = U512::from(BPS_DENOMINATOR - u64::from(fee_bps));
    let amount_in_after_fee = widen(amount_in).checked_mul(fee_adjusted)?;
    let numerator = amount_in_after_fee.checked_mul(widen(reserve_out))?;
    let denominator = widen(reserve_in)
        .checked_mul(U512::from(BPS_DENOMINATOR))?
        .checked_add(amount_in_after_fee)?;
    narrow(numerator / denominator)
}

/// Constant-product swap input required to receive exactly `amount_out`, with
/// a basis-point fee on the input (UniswapV2 `getAmountIn` generalized to
/// `fee_bps`):
///
/// `in = ceil((r_in * out * 10000) / ((r_out - out) * (10000 - fee_bps)))`
///
/// Evaluated in `U512` with exact ceiling rounding, which guarantees
/// `get_amount_out(get_amount_in(out)) >= out` at the same reserves.
///
/// Returns `Some(0)` for a zero output, `None` for `fee_bps >= 10000` (a full
/// fee makes any output unreachable), an empty reserve, `amount_out >=
/// reserve_out` (the pool can never be drained), or a product overflowing
/// `U512`.
pub fn get_amount_in(
    amount_out: U256,
    reserve_in: U256,
    reserve_out: U256,
    fee_bps: u16,
) -> Option<U256> {
    if u64::from(fee_bps) >= BPS_DENOMINATOR {
        return None;
    }
    if reserve_in.is_zero() || reserve_out.is_zero() {
        return None;
    }
    if amount_out >= reserve_out {
        return None;
    }
    if amount_out.is_zero() {
        return Some(U256::zero());
    }
    let fee_adjusted = U512::from(BPS_DENOMINATOR - u64::from(fee_bps));
    let numerator = widen(reserve_in)
        .checked_mul(widen(amount_out))?
        .checked_mul(U512::from(BPS_DENOMINATOR))?;
    let denominator = widen(reserve_out - amount_out).checked_mul(fee_adjusted)?;
    let (quot, rem) = numerator.div_mod(denominator);
    let rounded = if rem.is_zero() {
        quot
    } else {
        // quot < numerator <= U512::MAX / denominator with denominator >= 2
        // when rem != 0, so quot + 1 cannot overflow U512.
        quot + U512::one()
    };
    narrow(rounded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_div_basic() {
        assert_eq!(
            mul_div(U256::from(6u64), U256::from(7u64), U256::from(3u64)),
            Some(U256::from(14u64))
        );
    }

    #[test]
    fn mul_div_zero_denom() {
        assert_eq!(mul_div(U256::from(1u64), U256::from(1u64), U256::zero()), None);
    }

    #[test]
    fn mul_div_no_overflow_on_large_product() {
        // max * max / max == max, exercised through the U512 intermediate.
        assert_eq!(mul_div(U256::MAX, U256::MAX, U256::MAX), Some(U256::MAX));
    }

    #[test]
    fn mul_div_overflowing_quotient_is_none() {
        // max * max fits in U512, but the quotient (max^2) does not fit in U256.
        assert_eq!(mul_div(U256::MAX, U256::MAX, U256::one()), None);
    }

    #[test]
    fn mul_div_rounds_down_and_mul_div_up_rounds_up() {
        // 10 * 10 / 3 = 33.33..
        let (a, b, d) = (U256::from(10u64), U256::from(10u64), U256::from(3u64));
        assert_eq!(mul_div(a, b, d), Some(U256::from(33u64)));
        assert_eq!(mul_div_up(a, b, d), Some(U256::from(34u64)));
    }

    #[test]
    fn mul_div_up_exact_division_does_not_round() {
        assert_eq!(
            mul_div_up(U256::from(6u64), U256::from(7u64), U256::from(3u64)),
            Some(U256::from(14u64))
        );
    }

    #[test]
    fn mul_div_up_smallest_fraction_rounds_to_one() {
        // 1 * 1 / 2: floor is 0, ceil is 1.
        assert_eq!(
            mul_div(U256::one(), U256::one(), U256::from(2u64)),
            Some(U256::zero())
        );
        assert_eq!(
            mul_div_up(U256::one(), U256::one(), U256::from(2u64)),
            Some(U256::one())
        );
    }

    #[test]
    fn mul_div_up_zero_numerator_is_zero() {
        assert_eq!(
            mul_div_up(U256::zero(), U256::MAX, U256::from(7u64)),
            Some(U256::zero())
        );
    }

    #[test]
    fn mul_div_up_zero_denom_and_overflow_are_none() {
        assert_eq!(mul_div_up(U256::one(), U256::one(), U256::zero()), None);
        assert_eq!(mul_div_up(U256::MAX, U256::MAX, U256::one()), None);
    }

    #[test]
    fn mul_div_up_max_boundary_fits() {
        // max * max / max == max exactly: no round-up, still fits.
        assert_eq!(mul_div_up(U256::MAX, U256::MAX, U256::MAX), Some(U256::MAX));
    }

    #[test]
    fn full_mul_is_full_width() {
        assert_eq!(
            full_mul(U256::from(6u64), U256::from(7u64)),
            U512::from(42u64)
        );
        // max * max does not fit in U256 but must not truncate in U512.
        assert_eq!(full_mul(U256::MAX, U256::one()), widen(U256::MAX));
        assert_eq!(
            full_mul(U256::MAX, U256::MAX),
            widen(U256::MAX) * widen(U256::MAX)
        );
    }

    #[test]
    fn sqrt_trivial_inputs() {
        assert_eq!(sqrt(U256::zero()), U256::zero());
        assert_eq!(sqrt(U256::one()), U256::one());
    }

    #[test]
    fn sqrt_perfect_squares() {
        for n in [2u64, 3, 10, 255, 256, 65_535, 1_000_000] {
            let x = U256::from(n) * U256::from(n);
            assert_eq!(sqrt(x), U256::from(n), "sqrt({n}^2)");
        }
        // A large perfect square: (2^128 - 1)^2.
        let r = U256::MAX >> 128; // 2^128 - 1
        assert_eq!(sqrt(r * r), r);
    }

    #[test]
    fn sqrt_non_squares_floor() {
        assert_eq!(sqrt(U256::from(2u64)), U256::one());
        assert_eq!(sqrt(U256::from(3u64)), U256::one());
        assert_eq!(sqrt(U256::from(8u64)), U256::from(2u64));
        assert_eq!(sqrt(U256::from(99u64)), U256::from(9u64));
        // One below and one above a perfect square.
        assert_eq!(sqrt(U256::from(10_000u64) - U256::one()), U256::from(99u64));
        assert_eq!(sqrt(U256::from(10_000u64) + U256::one()), U256::from(100u64));
    }

    #[test]
    fn sqrt_max_is_2_pow_128_minus_1() {
        // floor(sqrt(2^256 - 1)) = 2^128 - 1.
        assert_eq!(sqrt(U256::MAX), U256::MAX >> 128);
    }

    #[test]
    fn sqrt_result_is_floor_invariant() {
        // r^2 <= x < (r+1)^2, checked via mul_div to stay in-range.
        for n in [12_345u64, 987_654_321, u64::MAX] {
            let x = U256::from(n);
            let r = sqrt(x);
            assert!(r * r <= x);
            assert!((r + U256::one()) * (r + U256::one()) > x);
        }
    }

    #[test]
    fn wad_ray_accessors_match_consts() {
        assert_eq!(wad(), U256::from(WAD));
        assert_eq!(ray(), U256::from(RAY));
        assert_eq!(ray(), wad() * U256::from(1_000_000_000u64));
    }

    #[test]
    fn wmul_wdiv_basic() {
        let two_wad = wad() * U256::from(2u64);
        let three_wad = wad() * U256::from(3u64);
        // 2.0 * 3.0 = 6.0
        assert_eq!(wmul(two_wad, three_wad), Some(wad() * U256::from(6u64)));
        // 3.0 / 2.0 = 1.5
        assert_eq!(
            wdiv(three_wad, two_wad),
            Some(U256::from(1_500_000_000_000_000_000u128))
        );
        // Floor rounding: (1 wei) * (1 wei) / WAD = 0.
        assert_eq!(wmul(U256::one(), U256::one()), Some(U256::zero()));
        // Division by zero.
        assert_eq!(wdiv(wad(), U256::zero()), None);
    }

    #[test]
    fn rmul_rdiv_basic() {
        let half_ray = ray() / U256::from(2u64);
        // 0.5 * 0.5 = 0.25
        assert_eq!(rmul(half_ray, half_ray), Some(ray() / U256::from(4u64)));
        // 1.0 / 0.5 = 2.0
        assert_eq!(rdiv(ray(), half_ray), Some(ray() * U256::from(2u64)));
        assert_eq!(rdiv(ray(), U256::zero()), None);
    }

    #[test]
    fn wmul_identity() {
        let x = U256::from(123_456_789u64) * wad();
        assert_eq!(wmul(x, wad()), Some(x));
        assert_eq!(wdiv(x, wad()), Some(x));
        assert_eq!(rmul(x, ray()), Some(x));
        assert_eq!(rdiv(x, ray()), Some(x));
    }

    #[test]
    fn get_amount_out_known_uniswap_value() {
        // Canonical UniswapV2 example: getAmountOut(1000, 10000, 10000) with a
        // 0.3% fee => floor(1000*997*10000 / (10000*1000 + 1000*997)) = 906.
        assert_eq!(
            get_amount_out(
                U256::from(1_000u64),
                U256::from(10_000u64),
                U256::from(10_000u64),
                30
            ),
            Some(U256::from(906u64))
        );
    }

    #[test]
    fn get_amount_out_zero_fee_is_pure_constant_product() {
        // out = in*r_out / (r_in + in) = 1000*10000/11000 = 909.
        assert_eq!(
            get_amount_out(
                U256::from(1_000u64),
                U256::from(10_000u64),
                U256::from(10_000u64),
                0
            ),
            Some(U256::from(909u64))
        );
    }

    #[test]
    fn get_amount_out_k_non_decreasing() {
        // (r_in + in) * (r_out - out) >= r_in * r_out, incl. dust amounts.
        let cases: [(u128, u128, u128); 6] = [
            (1, 10_000, 10_000),
            (3, 1_000_000, 5),
            (1_000, 10_000, 10_000),
            (123_456_789, 10u128.pow(18), 10u128.pow(18)),
            (10u128.pow(18), 5 * 10u128.pow(18), 3 * 10u128.pow(18)),
            (7, 11, 13),
        ];
        for (amount_in, r_in, r_out) in cases {
            let (a, ri, ro) = (U256::from(amount_in), U256::from(r_in), U256::from(r_out));
            let out = get_amount_out(a, ri, ro, 30).expect("must produce an output");
            assert!(out <= ro, "output must not exceed reserve_out");
            let k_before = widen(ri) * widen(ro);
            let k_after = widen(ri + a) * widen(ro - out);
            assert!(
                k_after >= k_before,
                "k decreased for in={amount_in} r_in={r_in} r_out={r_out}"
            );
        }
    }

    #[test]
    fn get_amount_out_zero_input_is_zero() {
        assert_eq!(
            get_amount_out(U256::zero(), U256::from(10u64), U256::from(10u64), 30),
            Some(U256::zero())
        );
    }

    #[test]
    fn get_amount_out_empty_reserves_is_none() {
        let one = U256::one();
        assert_eq!(get_amount_out(one, U256::zero(), one, 30), None);
        assert_eq!(get_amount_out(one, one, U256::zero(), 30), None);
    }

    #[test]
    fn get_amount_out_fee_over_100_percent_is_none() {
        let x = U256::from(1_000u64);
        assert_eq!(get_amount_out(x, x, x, 10_001), None);
    }

    #[test]
    fn get_amount_out_full_fee_yields_zero() {
        // fee = 100% => effective input is zero => output zero.
        let x = U256::from(1_000u64);
        assert_eq!(get_amount_out(x, x, x, 10_000), Some(U256::zero()));
    }

    #[test]
    fn get_amount_in_known_uniswap_value() {
        // Inverse of the canonical example: receiving 906 out of a
        // 10000/10000 pool at 0.3% requires exactly 1000 in.
        assert_eq!(
            get_amount_in(
                U256::from(906u64),
                U256::from(10_000u64),
                U256::from(10_000u64),
                30
            ),
            Some(U256::from(1_000u64))
        );
    }

    #[test]
    fn get_amount_in_roundtrip_covers_requested_output() {
        // get_amount_out(get_amount_in(out)) >= out at the same reserves, and
        // paying one unit less must NOT reach the target (ceil is tight).
        let cases: [(u128, u128, u128); 6] = [
            (1, 10_000, 10_000),
            (906, 10_000, 10_000),
            (4, 1_000_000, 5),
            (123_456, 10u128.pow(18), 10u128.pow(18)),
            (10u128.pow(17), 5 * 10u128.pow(18), 3 * 10u128.pow(18)),
            (10, 11, 13_000),
        ];
        for (amount_out, r_in, r_out) in cases {
            let (out, ri, ro) = (U256::from(amount_out), U256::from(r_in), U256::from(r_out));
            let needed = get_amount_in(out, ri, ro, 30).expect("must produce an input");
            let got = get_amount_out(needed, ri, ro, 30).expect("must swap");
            assert!(got >= out, "roundtrip lost output for out={amount_out}");
            let short = get_amount_out(needed - U256::one(), ri, ro, 30).expect("must swap");
            assert!(short < out, "ceil not tight for out={amount_out}");
        }
    }

    #[test]
    fn get_amount_in_zero_output_is_zero() {
        assert_eq!(
            get_amount_in(U256::zero(), U256::from(10u64), U256::from(10u64), 30),
            Some(U256::zero())
        );
    }

    #[test]
    fn get_amount_in_draining_the_reserve_is_none() {
        let r = U256::from(1_000u64);
        assert_eq!(get_amount_in(r, r, r, 30), None);
        assert_eq!(get_amount_in(r + U256::one(), r, r, 30), None);
    }

    #[test]
    fn get_amount_in_empty_reserves_is_none() {
        let one = U256::one();
        assert_eq!(get_amount_in(one, U256::zero(), one, 30), None);
        assert_eq!(get_amount_in(one, one, U256::zero(), 30), None);
    }

    #[test]
    fn get_amount_in_full_or_excess_fee_is_none() {
        let x = U256::from(1_000u64);
        // 100% fee: no input can ever produce output — unreachable target.
        assert_eq!(get_amount_in(U256::one(), x, x, 10_000), None);
        assert_eq!(get_amount_in(U256::one(), x, x, 10_001), None);
    }

    #[test]
    fn get_amount_in_zero_fee_is_pure_constant_product() {
        // in = ceil(r_in*out/(r_out-out)) = ceil(10000*909/9091) = 1000.
        assert_eq!(
            get_amount_in(
                U256::from(909u64),
                U256::from(10_000u64),
                U256::from(10_000u64),
                0
            ),
            Some(U256::from(1_000u64))
        );
    }

    #[test]
    fn get_amount_out_output_strictly_below_reserve_out() {
        // Even for a huge trade the pool can never be fully drained.
        let out = get_amount_out(
            U256::from(u128::MAX),
            U256::from(1_000u64),
            U256::from(1_000u64),
            30,
        )
        .expect("fits");
        assert!(out < U256::from(1_000u64));
    }
}

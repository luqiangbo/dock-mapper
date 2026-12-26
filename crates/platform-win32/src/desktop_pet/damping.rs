//! Closed-form critically damped state. A pause is substepped by the caller;
//! position and velocity remain continuous when a goal changes.
pub fn spring(x: &mut f64, v: &mut f64, goal: f64, halflife: f64, dt: f64) {
    let w = std::f64::consts::LN_2 / halflife.max(0.001);
    let offset = *x - goal;
    let j = *v + w * offset;
    let e = (-w * dt).exp();
    *x = goal + (offset + j * dt) * e;
    *v = (*v - w * j * dt) * e;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splitting_a_frame_does_not_change_the_spring_solution() {
        let (mut x, mut v) = (4.0, 2.0);
        spring(&mut x, &mut v, 10.0, 0.08, 0.1);
        let (mut a, mut b) = (4.0, 2.0);
        for _ in 0..10 {
            spring(&mut a, &mut b, 10.0, 0.08, 0.01);
        }
        assert!((x - a).abs() < 1e-9);
        assert!((v - b).abs() < 1e-9);
    }
}

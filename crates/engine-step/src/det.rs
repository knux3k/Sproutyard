//! Float functions that give the same bits on every system (decision 0790, area rules of
//! `docs/ai/roadmap/cad.md`). The standard library's `sin`, `cos`, `tan`, `acos`, `asin`,
//! `atan2`, `hypot` and the hyperbolic functions call the platform's maths library, whose last bit differs between
//! Windows and Linux; a mesh made with them would differ too, and so would any collider built
//! from it. These call the pure Rust `libm` instead. `sqrt` and the four operations are exact
//! under IEEE 754 and stay as they are.

pub(crate) trait Det: Copy {
    fn sin_d(self) -> Self;
    fn cos_d(self) -> Self;
    fn sin_cos_d(self) -> (Self, Self);
    fn tan_d(self) -> Self;
    fn acos_d(self) -> Self;
    fn asin_d(self) -> Self;
    fn atan2_d(self, x: Self) -> Self;
    fn hypot_d(self, y: Self) -> Self;
    fn sinh_d(self) -> Self;
    fn cosh_d(self) -> Self;
    fn asinh_d(self) -> Self;
    /// `self` squared (the only power the kernel takes).
    fn sq(self) -> Self;
}

impl Det for f64 {
    fn sin_d(self) -> f64 {
        libm::sin(self)
    }
    fn cos_d(self) -> f64 {
        libm::cos(self)
    }
    fn sin_cos_d(self) -> (f64, f64) {
        libm::sincos(self)
    }
    fn tan_d(self) -> f64 {
        libm::tan(self)
    }
    fn acos_d(self) -> f64 {
        libm::acos(self)
    }
    fn asin_d(self) -> f64 {
        libm::asin(self)
    }
    fn atan2_d(self, x: f64) -> f64 {
        libm::atan2(self, x)
    }
    fn hypot_d(self, y: f64) -> f64 {
        libm::hypot(self, y)
    }
    fn sinh_d(self) -> f64 {
        libm::sinh(self)
    }
    fn cosh_d(self) -> f64 {
        libm::cosh(self)
    }
    fn asinh_d(self) -> f64 {
        libm::asinh(self)
    }
    fn sq(self) -> f64 {
        self * self
    }
}

//! The few matrix operations block models need, in the conventions of BlueMap's `MatrixM4f`:
//! every operation is applied *after* the ones before it.

/// A vector.
pub type Vec3 = [f32; 3];

/// An affine transform (the upper three rows of a 4×4 matrix).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 3]);

impl Mat4 {
    /// Changes nothing.
    pub const IDENTITY: Mat4 = Mat4([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);

    /// `self`, then `next`.
    #[must_use]
    pub fn then(self, next: Mat4) -> Mat4 {
        let (a, b) = (next.0, self.0);
        let mut out = [[0.0; 4]; 3];
        for (row, out) in a.iter().zip(&mut out) {
            for (column, out) in out.iter_mut().enumerate() {
                *out = row[0] * b[0][column] + row[1] * b[1][column] + row[2] * b[2][column];
            }
            out[3] += row[3];
        }
        Mat4(out)
    }

    /// Then moved.
    #[must_use]
    pub fn translate(self, [x, y, z]: Vec3) -> Mat4 {
        let mut m = self;
        m.0[0][3] += x;
        m.0[1][3] += y;
        m.0[2][3] += z;
        m
    }

    /// Then scaled.
    #[must_use]
    pub fn scale(self, factors: Vec3) -> Mat4 {
        let mut m = self;
        for (row, factor) in m.0.iter_mut().zip(factors) {
            for v in row {
                *v *= factor;
            }
        }
        m
    }

    /// Then rotated by angles in degrees: roll (z), then pitch (x), then yaw (y).
    #[must_use]
    pub fn rotate_yxz(self, pitch: f32, yaw: f32, roll: f32) -> Mat4 {
        let half = |degrees: f32| (f64::from(degrees).to_radians() * 0.5).sin_cos();
        let ((sx, cx), (sy, cy), (sz, cz)) = (half(pitch), half(yaw), half(roll));
        let (cysx, sycx, sysx, cycx) = (cy * sx, sy * cx, sy * sx, cy * cx);
        let qx = (cysx * cz + sycx * sz) as f32;
        let qy = (sycx * cz - cysx * sz) as f32;
        let qz = (cycx * sz - sysx * cz) as f32;
        let qw = (cycx * cz + sysx * sz) as f32;
        self.then(Mat4([
            [
                1.0 - 2.0 * qy * qy - 2.0 * qz * qz,
                2.0 * qx * qy - 2.0 * qw * qz,
                2.0 * qx * qz + 2.0 * qw * qy,
                0.0,
            ],
            [
                2.0 * qx * qy + 2.0 * qw * qz,
                1.0 - 2.0 * qx * qx - 2.0 * qz * qz,
                2.0 * qy * qz - 2.0 * qw * qx,
                0.0,
            ],
            [
                2.0 * qx * qz - 2.0 * qw * qy,
                2.0 * qy * qz + 2.0 * qx * qw,
                1.0 - 2.0 * qx * qx - 2.0 * qy * qy,
                0.0,
            ],
        ]))
    }

    /// A point transformed.
    pub fn point(&self, v: Vec3) -> Vec3 {
        let d = self.direction(v);
        [
            d[0] + self.0[0][3],
            d[1] + self.0[1][3],
            d[2] + self.0[2][3],
        ]
    }

    /// A direction transformed (rotated and scaled, not moved).
    pub fn direction(&self, v: Vec3) -> Vec3 {
        self.0
            .map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
    }
}

/// The dot product.
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The cross product.
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Scaled to length 1 (zero stays zero).
pub fn normalize(v: Vec3) -> Vec3 {
    let length = dot(v, v).sqrt();
    if length == 0.0 {
        v
    } else {
        v.map(|c| c / length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) {
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5),
            "{a:?} is not {b:?}"
        );
    }

    #[test]
    fn operations_apply_in_the_order_they_are_written() {
        let m = Mat4::IDENTITY
            .translate([1.0, 0.0, 0.0])
            .scale([2.0, 2.0, 2.0]);
        close(m.point([1.0, 1.0, 1.0]), [4.0, 2.0, 2.0]);
        close(m.direction([1.0, 1.0, 1.0]), [2.0, 2.0, 2.0]);
    }

    #[test]
    fn a_block_state_rotation_of_90_degrees_turns_north_to_east() {
        // Blockstate files rotate clockwise seen from above: `y: 90` turns north to east.
        let m = Mat4::IDENTITY.rotate_yxz(-0.0, -90.0, -0.0);
        close(m.direction([0.0, 0.0, -1.0]), [1.0, 0.0, 0.0]);
        close(m.direction([1.0, 0.0, 0.0]), [0.0, 0.0, 1.0]);
        // `x: 90` turns up to north.
        let m = Mat4::IDENTITY.rotate_yxz(-90.0, 0.0, 0.0);
        close(m.direction([0.0, 1.0, 0.0]), [0.0, 0.0, -1.0]);
    }

    #[test]
    fn then_equals_applying_both() {
        let a = Mat4::IDENTITY
            .rotate_yxz(30.0, 40.0, 50.0)
            .translate([1.0, 2.0, 3.0]);
        let b = Mat4::IDENTITY
            .scale([1.0, 2.0, 0.5])
            .rotate_yxz(0.0, 10.0, 0.0);
        close(
            a.then(b).point([4.0, 5.0, 6.0]),
            b.point(a.point([4.0, 5.0, 6.0])),
        );
    }

    #[test]
    fn normals() {
        close(cross([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
        close(normalize([0.0, 3.0, 4.0]), [0.0, 0.6, 0.8]);
        close(normalize([0.0; 3]), [0.0; 3]);
    }
}

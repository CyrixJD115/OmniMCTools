//! Building masks in world coordinates. Each mask spans the full selection,
//! including when a chunk or section boundary cuts through the shape.

use crate::Sel;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Box,
    Walls,
    Shell,
    Frame,
    Cylinder,
    Tube,
    Ellipsoid,
    SphereShell,
    Dome,
}

impl Shape {
    pub const ALL: [Self; 9] = [
        Self::Box, Self::Walls, Self::Shell, Self::Frame,
        Self::Cylinder, Self::Tube, Self::Ellipsoid, Self::SphereShell, Self::Dome,
    ];

    /// Test a block center against the shape. For a curved surface the
    /// shell consists of cells with a face exposed to the outside. This
    /// keeps the shell connected and one block thick even at small radii.
    pub fn contains(self, bounds: Sel, x: i32, y: i32, z: i32) -> bool {
        if !bounds.contains(x, y, z) {
            return false;
        }
        let edge = |i: usize, v| v == bounds.min[i] || v == bounds.max[i];
        match self {
            Self::Box => return true,
            Self::Walls => return edge(0, x) || edge(2, z),
            Self::Shell => return edge(0, x) || edge(1, y) || edge(2, z),
            Self::Frame => return edge(0, x) as u8 + edge(1, y) as u8 + edge(2, z) as u8 >= 2,
            _ => {}
        }
        // Use twice the distance from the center so even diameters are
        // symmetric. The neighbor farthest from center on each axis
        // determines whether either face on that axis is exposed.
        let axis = |i: usize, v: i32| {
            let offset = (v as f64 - bounds.min[i] as f64) * 2.;
            let span = bounds.max[i] as f64 - bounds.min[i] as f64;
            let (d, diameter) = if i == 1 && self == Self::Dome {
                (offset, 2. * span + 1.)
            } else {
                ((offset - span).abs(), span + 1.)
            };
            ((d / diameter).powi(2), 4. * (d + 1.) / diameter.powi(2))
        };
        let (dx, nx) = axis(0, x);
        let (dz, nz) = axis(2, z);
        let (dy, ny) = if matches!(self, Self::Cylinder | Self::Tube) { (0., 0.) } else { axis(1, y) };
        let radius = dx + dy + dz;
        radius <= 1. && (matches!(self, Self::Cylinder | Self::Ellipsoid) || radius + nx.max(ny).max(nz) > 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_counts_cover_negative_coordinates_and_chunk_seams() {
        let bounds = Sel::new([-2, 14, -2], [2, 18, 2]);
        let count = |shape: Shape| {
            (-2..=2).flat_map(|x| (14..=18).flat_map(move |y| (-2..=2).map(move |z| (x, y, z))))
                .filter(|&(x, y, z)| shape.contains(bounds, x, y, z)).count()
        };
        assert_eq!(count(Shape::Box), 125);
        assert_eq!(count(Shape::Walls), 80);
        assert_eq!(count(Shape::Shell), 98);
        assert_eq!(count(Shape::Frame), 44);
        assert_eq!(count(Shape::Cylinder), 105);
        assert_eq!(count(Shape::Tube), 60);
        assert_eq!(count(Shape::Ellipsoid), 81);
        assert!(Shape::SphereShell.contains(bounds, 0, 18, 0));
        assert!(!Shape::SphereShell.contains(bounds, 0, 16, 0));
        assert!(Shape::Dome.contains(bounds, 0, 18, 0));
        assert!(!Shape::Dome.contains(bounds, 0, 14, 0));
        for shape in Shape::ALL {
            assert!(shape.contains(Sel::new([1; 3], [1; 3]), 1, 1, 1));
            let even = Sel::new([-2; 3], [1; 3]);
            for x in -2..=1 {
                assert_eq!(shape.contains(even, x, 1, 0), shape.contains(even, -1-x, 1, 0));
            }
        }
    }
}

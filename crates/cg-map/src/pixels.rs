use cg_core::CellKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapColors {
    pub walkable: [u8; 4],
    pub wall: [u8; 4],
    pub wall_interior: [u8; 4],
    pub unexplored: [u8; 4],
    pub teleport: [u8; 4],
}

impl Default for MapColors {
    fn default() -> Self {
        Self {
            walkable: [226, 231, 238, 255],
            wall: [87, 96, 112, 255],
            wall_interior: [22, 26, 34, 255],
            unexplored: [104, 113, 126, 255],
            teleport: [203, 88, 199, 255],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapPixels {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl MapPixels {
    pub fn from_kinds(width: usize, height: usize, kinds: &[CellKind], colors: MapColors) -> Self {
        assert_eq!(
            width * height,
            kinds.len(),
            "cell count must match map dimensions"
        );
        let mut rgba = Vec::with_capacity(kinds.len() * 4);
        for kind in kinds {
            let color = match kind {
                CellKind::Walkable => colors.walkable,
                CellKind::Wall => colors.wall,
                CellKind::WallInterior => colors.wall_interior,
                CellKind::Unexplored => colors.unexplored,
                CellKind::Teleport => colors.teleport,
            };
            rgba.extend_from_slice(&color);
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    pub fn pixel(&self, east: usize, south: usize) -> [u8; 4] {
        assert!(
            east < self.width && south < self.height,
            "pixel is outside map"
        );
        let offset = (east + south * self.width) * 4;
        self.rgba[offset..offset + 4].try_into().unwrap()
    }
}

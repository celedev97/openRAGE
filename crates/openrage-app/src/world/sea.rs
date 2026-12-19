//! Where GTA V has sea: the rectangles and triangles of `water.xml` at
//! height 0, as a map of the world. Where none lies there is no water, so
//! a tunnel below 0 stays dry.

use super::lakes::{ABOVE_SEA, Quad, Shape, quads};
use crate::gta6::water::{NO_SEA, WaterMap};

/// The side of a texel (metres): the game's waters have their edges on multiples of 4, few on 2.
const TEXEL: f32 = 4.0;
/// The most texels from side to side; a larger world (of a mod) gets larger texels.
const MOST: f32 = 4096.0;

/// Where the sea of `water.xml` is; `None` if it has none.
///
/// Around the outermost waters lies a rim of sea: the game's own go to the
/// edge of its world, and beyond that is the open sea.
pub fn parse(xml: &str) -> Option<WaterMap> {
    let sea: Vec<Quad> = quads(xml).into_iter().filter(|q| q.height.abs() <= ABOVE_SEA).collect();
    let first = sea.first()?.area;
    let [w, s, e, n] = sea
        .iter()
        .fold(first, |a, q| [a[0].min(q.area[0]), a[1].min(q.area[1]), a[2].max(q.area[2]), a[3].max(q.area[3])]);
    let mut texel = TEXEL;
    while (e - w).max(n - s) / texel > MOST {
        texel *= 2.0;
    }
    // On whole texels, with the rim.
    let west = (w / texel).floor() * texel - texel;
    let north = (n / texel).ceil() * texel + texel;
    let columns = ((e - west) / texel).ceil() as usize + 1;
    let rows = ((north - s) / texel).ceil() as usize + 1;
    let mut heights = vec![NO_SEA; columns * rows];
    for row in 0..rows {
        let y = north - (row as f32 + 0.5) * texel;
        let line = &mut heights[row * columns..(row + 1) * columns];
        // What reaches beyond the outermost waters is the rim.
        if y + texel / 2.0 > n || y - texel / 2.0 < s {
            line.fill(0.0);
        }
        let inside = |column: usize| {
            let left = west + column as f32 * texel;
            left >= w && left + texel <= e
        };
        (0..columns).filter(|c| !inside(*c)).for_each(|c| line[c] = 0.0);
        for q in sea.iter().filter(|q| (q.area[1]..=q.area[3]).contains(&y)) {
            let Some((from, to)) = across(q, y) else { continue };
            // The texels whose middle lies in it.
            let first = ((from - west) / texel - 0.5).ceil().max(0.0) as usize;
            let end = (((to - west) / texel - 0.5).floor() + 1.0).max(0.0) as usize;
            if let Some(wet) = line.get_mut(first..end.min(columns)) {
                wet.fill(0.0);
            }
        }
    }
    Some(WaterMap {
        west,
        north,
        size: [columns as f32 * texel, rows as f32 * texel],
        columns: columns as u32,
        rows: rows as u32,
        heights,
    })
}

/// From where to where (west to east) a water reaches at `y`.
fn across(q: &Quad, y: f32) -> Option<(f32, f32)> {
    let [w, s, e, n] = q.area;
    let up = (y - s) / (n - s);
    // How much of the width there is at this height.
    let wide = (e - w)
        * match q.shape {
            Shape::Whole => 1.0,
            Shape::SouthWest | Shape::SouthEast => 1.0 - up,
            Shape::NorthWest | Shape::NorthEast => up,
        };
    let span = match q.shape {
        Shape::Whole | Shape::SouthWest | Shape::NorthWest => (w, w + wide),
        Shape::SouthEast | Shape::NorthEast => (e - wide, e),
    };
    (0.0..=1.0).contains(&up).then_some(span)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A water file with these: west, south, east, north, type, height, whether invisible.
    fn file(waters: &[([i32; 4], u8, f32, bool)]) -> String {
        let items: String = waters
            .iter()
            .map(|([w, s, e, n], kind, z, hidden)| {
                format!(
                    r#"<Item><minX value="{w}" /><maxX value="{e}" /><minY value="{s}" /><maxY value="{n}" /><Type value="{kind}" /><IsInvisible value="{hidden}" /><z value="{z}" /></Item>"#
                )
            })
            .collect();
        format!("<WaterData><WaterQuads>{items}</WaterQuads></WaterData>")
    }

    fn wet(map: &WaterMap, x: f32, y: f32) -> bool {
        map.height_at(x, y).unwrap() < NO_SEA
    }

    #[test]
    fn the_sea_is_only_where_the_file_has_water_at_zero() {
        let map = parse(&file(&[
            ([-400, -400, 400, -200], 0, 0.0, false),
            ([-400, 200, 400, 400], 0, 0.0, false),
            // A lake and water the game does not draw.
            ([-100, -100, 0, 0], 0, 30.0, false),
            ([0, 0, 100, 100], 0, 0.0, true),
        ]))
        .unwrap();
        assert!(wet(&map, 0.0, -300.0) && wet(&map, 0.0, 300.0));
        assert!(wet(&map, 398.0, 202.0) && !wet(&map, 390.0, 198.0), "the edge is where the file has it");
        for (x, y) in [(0.0, 190.0), (-50.0, -50.0), (50.0, 50.0), (390.0, 0.0)] {
            assert!(!wet(&map, x, y), "no sea at {x}, {y}");
        }
    }

    #[test]
    fn around_the_outermost_waters_is_open_sea() {
        let map = parse(&file(&[([-400, -400, -390, -390], 0, 0.0, false), ([390, 390, 400, 400], 0, 0.0, false)]));
        let map = map.unwrap();
        assert!(!wet(&map, 0.0, 0.0) && !wet(&map, -398.0, 398.0));
        for (x, y) in [(-402.0, 0.0), (402.0, 0.0), (0.0, -402.0), (0.0, 402.0)] {
            assert!(wet(&map, x, y), "sea at {x}, {y}");
        }
    }

    #[test]
    fn triangles_have_their_right_angle_where_their_type_says() {
        // Which of the sides west, north, east, south are wet, at their middles.
        let sides = |kind| {
            let map = parse(&file(&[([0, 0, 200, 100], kind, 0.0, false)])).unwrap();
            [(30.0, 50.0), (100.0, 85.0), (170.0, 50.0), (100.0, 15.0)].map(|(x, y)| wet(&map, x, y))
        };
        assert_eq!(sides(0), [true; 4]);
        assert_eq!(sides(1), [true, false, false, true], "south-west");
        assert_eq!(sides(2), [true, true, false, false], "north-west");
        assert_eq!(sides(3), [false, true, true, false], "north-east");
        assert_eq!(sides(4), [false, false, true, true], "south-east");
    }

    #[test]
    fn a_huge_world_gets_larger_texels() {
        let map = parse(&file(&[([-100_000, -50_000, 100_000, 50_000], 0, 0.0, false)])).unwrap();
        assert!(map.columns <= 4100 && map.rows <= 4100);
        assert_eq!(map.heights.len(), (map.columns * map.rows) as usize);
        assert!(wet(&map, 99_990.0, -49_990.0));
    }

    #[test]
    fn without_sea_nothing_is_known() {
        assert!(parse("not xml").is_none());
        assert!(parse(&file(&[([0, 0, 8, 8], 0, 30.0, false)])).is_none());
        assert!(parse(&file(&[([8, 0, 0, 8], 0, 0.0, false)])).is_none(), "turned inside out");
    }
}

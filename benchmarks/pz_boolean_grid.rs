//! Print native Blood tests using the pinned pz-render library as the oracle.
use pz_render::image::BooleanGrid;

fn main() {
    println!("namespace ba_pz_render");
    for width in [-1, 0, 1, 31, 32, 33, 63, 64, 65] {
        for height in [-1, 0, 2] {
            println!("test \"grid {width} by {height}\" {{");
            let mut grid = BooleanGrid::new(width, height);
            println!("    let grid = image__BooleanGrid_new({width}, {height})");
            let points = [
                (-1, 0),
                (0, -1),
                (0, 0),
                (1, 0),
                (30, 0),
                (31, 0),
                (32, 0),
                (33, 0),
                (63, 0),
                (64, 0),
                (0, 1),
                (width - 1, 1),
                (width, 1),
                (0, 2),
            ];
            for phase in 0..4 {
                if phase == 2 {
                    grid.fill();
                    println!("    image__BooleanGrid_fill(mut grid)");
                } else if phase != 0 {
                    let bit = phase == 1;
                    for &(x, y) in points.iter().step_by(2) {
                        grid.set_value(x, y, bit);
                        println!("    image__BooleanGrid_set_value(mut grid, {x}, {y}, {bit})");
                    }
                }
                for (x, y) in points {
                    let expected = grid.value(x, y);
                    println!("    assert image__BooleanGrid_value(grid, {x}, {y}) == {expected}");
                }
            }
            println!("}}");
        }
    }
}

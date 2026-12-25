//! How a page's buttons and cards share the phone's screen. web/index.html does exactly the same, so
//! the editor on the laptop shows what the phone will.

/// Columns and rows that something takes up.
pub type Size = (usize, usize);

/// How large one cell gets, however few things there are.
const WIDEST: f32 = 200.0;
const HIGHEST: f32 = 190.0;
/// Lower than this is hard to press, so the page scrolls instead, with cells of a comfortable height.
const LOWEST: f32 = 52.0;
const COMFORTABLE: f32 = 60.0;

/// Puts each thing in the first place it fits, left to right and top to bottom.
/// Returns their (column, row) and how many rows it takes.
pub fn pack(columns: usize, sizes: &[Size]) -> (Vec<Size>, usize) {
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let mut places = Vec::with_capacity(sizes.len());
    for &(wide, high) in sizes {
        let wide = wide.min(columns);
        let mut slot = 0;
        let (column, row) = loop {
            let (column, row) = (slot % columns, slot / columns);
            while taken.len() < row + high {
                taken.push(vec![false; columns]);
            }
            if column + wide <= columns
                && taken[row..row + high].iter().all(|line| line[column..column + wide].iter().all(|taken| !taken))
            {
                break (column, row);
            }
            slot += 1;
        };
        for line in &mut taken[row..row + high] {
            line[column..column + wide].fill(true);
        }
        places.push((column, row));
    }
    let rows = places.iter().zip(sizes).map(|((_, row), (_, high))| row + high).max().unwrap_or(0);
    (places, rows)
}

/// The number of columns that makes everything largest without scrolling, and how high a row is then.
/// All lengths are the phone's.
pub fn arrange(wide: f32, high: f32, gap: f32, sizes: &[Size]) -> (usize, f32) {
    let least = ((wide + gap) / (WIDEST + gap)).ceil().max(1.0) as usize;
    let least = sizes.iter().map(|size| size.0).max().unwrap_or(1).max(least);
    let most = sizes.iter().map(|size| size.0).sum::<usize>().max(least);
    let mut best: Option<(f32, usize, f32)> = None;
    for columns in least..=most {
        let rows = pack(columns, sizes).1.max(1) as f32;
        let w = (wide - gap * (columns - 1) as f32) / columns as f32;
        let h = ((high - gap * (rows - 1.0)) / rows).min(HIGHEST);
        if best.is_some() && w < 62.0 {
            break;
        }
        let fits = h >= LOWEST;
        let score = if fits { 1000.0 + w.min(h * 1.2) } else { w.min(80.0) - (w - 80.0).abs() / 10.0 };
        if best.is_none_or(|(most, ..)| score > most) {
            best = Some((score, columns, if fits { h } else { COMFORTABLE }));
        }
    }
    best.map_or((1, COMFORTABLE), |(_, columns, height)| (columns, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things_fill_the_holes_beside_large_ones() {
        // A 2x2, then five small ones: two beside it, two more on the next row, and one below.
        let (places, rows) = pack(4, &[(2, 2), (1, 1), (1, 1), (1, 1), (1, 1), (1, 1)]);
        assert_eq!((places, rows), (vec![(0, 0), (2, 0), (3, 0), (2, 1), (3, 1), (0, 2)], 3));
        // A wide one that no longer fits on the row leaves a hole, and the next small one takes it.
        let (places, rows) = pack(3, &[(1, 1), (1, 1), (2, 1), (1, 1)]);
        assert_eq!((places, rows), (vec![(0, 0), (1, 0), (0, 1), (2, 0)], 2));
        // Wider than the screen: as wide as there is room for.
        assert_eq!(pack(2, &[(4, 1), (1, 1)]), (vec![(0, 0), (0, 1)], 2));
        assert_eq!(pack(3, &[]), (vec![], 0));
    }

    #[test]
    fn nothing_overlaps_or_sticks_out() {
        let mut seed = 7u32;
        let mut any = |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % most
        };
        for _ in 0..300 {
            let columns = any(6) as usize + 2;
            let sizes: Vec<Size> = (0..any(14)).map(|_| (any(4) as usize + 1, any(4) as usize + 1)).collect();
            let (places, rows) = pack(columns, &sizes);
            let mut taken = vec![vec![false; columns]; rows];
            for (&(column, row), &(wide, high)) in places.iter().zip(&sizes) {
                for line in &mut taken[row..row + high] {
                    for cell in &mut line[column..column + wide.min(columns)] {
                        assert!(!std::mem::replace(cell, true));
                    }
                }
            }
        }
    }

    #[test]
    fn the_columns_suit_the_screen() {
        let (upright, sideways) = ((362.0, 480.0), (640.0, 260.0));
        let small = |many: usize| vec![(1, 1); many];
        let columns = |(wide, high): (f32, f32), gap: f32, sizes: &[Size]| arrange(wide, high, gap, sizes).0;
        assert_eq!(columns(upright, 10.0, &small(20)), 4);
        assert_eq!(columns(sideways, 8.0, &small(20)), 7);
        // Something four wide needs four columns, however few things there are.
        assert_eq!(columns(upright, 10.0, &[(4, 2), (1, 1)]), 4);
        // A single button doesn't fill the whole screen, and too many scroll.
        assert_eq!(arrange(upright.0, upright.1, 10.0, &small(1)), (2, HIGHEST));
        assert_eq!(arrange(upright.0, upright.1, 10.0, &small(90)).1, COMFORTABLE);
        assert_eq!(columns(upright, 10.0, &[]), 2);
    }
}

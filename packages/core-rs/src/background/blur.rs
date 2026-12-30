//! Fold the repeated bilinear blur into a single matrix per axis. Both backends
//! use the same packed rows, including the heavier samples at the edges.
const N: usize = 128;
type Row = [f32; N];

fn weights(passes: usize, r: usize) -> Row {
    let mut row = [0.; N];
    row[r] = 1.;
    for pass in (0..passes).rev() {
        let mut next = [0.; N];
        for (i, w) in row.into_iter().enumerate() {
            let w = w / 4.;
            next[i.saturating_sub(pass + 1)] += w;
            next[i.saturating_sub(pass)] += w;
            next[(i + pass).min(N - 1)] += w;
            next[(i + pass + 1).min(N - 1)] += w;
        }
        row = next;
    }
    row
}

pub fn dimensions(passes: usize) -> (usize, usize) {
    match passes {
        0..=4 => (N, N),
        5..=7 => (64, N),
        _ => (32, 64),
    }
}

pub fn scale(passes: usize) -> f64 {
    let (_, size) = dimensions(passes);
    (N * (size - 1)) as f64 / ((N - 1) * size) as f64
}

pub fn kernel(passes: usize) -> Vec<f32> {
    let (cells, size) = dimensions(passes);
    let mut rows: Vec<Row> = (0..N).map(|r| weights(passes, r)).collect();
    if size < N {
        // Spread fewer samples over the same endpoints. Compensate for half
        // the error from linear interpolation by moving each a little outward.
        let spread: Vec<Row> = (0..size)
            .map(|r| {
                let at = (r * (N - 1)) as f64 / (size - 1) as f64;
                let i = (at as usize).min(N - 2);
                std::array::from_fn(|c| {
                    let w = rows[i][c] as f64;
                    (w + (rows[i + 1][c] as f64 - w) * (at - i as f64)) as f32
                })
            })
            .collect();
        rows.truncate(size);
        for (r, row) in rows.iter_mut().enumerate() {
            for (c, out) in row.iter_mut().enumerate() {
                let w = spread[r][c] as f64;
                let before = spread[r.saturating_sub(1)][c] as f64;
                let after = spread[(r + 1).min(size - 1)][c] as f64;
                *out = (w - (before - 2. * w + after) / 16.) as f32;
            }
        }
    }
    let mut share = [0f32; N];
    let step = N / cells;
    let mut taps = 0;
    let mut starts = Vec::with_capacity(size);
    for row in &mut rows {
        let mut sums = [0f32; N];
        for (i, w) in row.iter().enumerate() {
            share[i] += w;
            sums[i / step] += w;
        }
        *row = sums;
        let used = |w: &f32| w.abs() > 1e-5;
        let start = row.iter().position(used).unwrap();
        taps = taps.max(row.iter().rposition(used).unwrap() + 1 - start);
        starts.push(start);
    }
    for cell in share.chunks_exact_mut(step) {
        let total: f64 = cell.iter().map(|&w| w as f64).sum();
        for w in cell {
            *w = (*w as f64 / total) as f32;
        }
    }
    let mut data = Vec::with_capacity(2 + N + size * (1 + taps));
    data.extend([cells as f32, taps as f32]);
    data.extend(share);
    for (row, start) in rows.iter().zip(starts) {
        let first = start.min(cells - taps);
        data.push(first as f32);
        data.extend(&row[first..first + taps]);
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_rows_cover_the_image_and_preserve_flat_color() {
        for passes in [0, 1, 4, 5, 7, 8, 16, 40] {
            let data = kernel(passes);
            let (cells, size) = dimensions(passes);
            let taps = data[1] as usize;
            assert_eq!(data.len(), 2 + N + size * (1 + taps));
            for cell in data[2..2 + N].chunks_exact(N / cells) {
                assert!((cell.iter().sum::<f32>() - 1.).abs() < 1e-5);
            }
            for row in data[2 + N..].chunks_exact(taps + 1) {
                assert!(row[0] as usize + taps <= cells);
                assert!((row[1..].iter().sum::<f32>() - 1.).abs() < 0.001);
            }
        }
    }
}

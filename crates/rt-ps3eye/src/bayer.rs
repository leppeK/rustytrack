/// Bayer mosaic to luminance with a 3x3 `[1 2 1]` binomial kernel. On any
/// 2x2 colour filter layout this weighs R:G:B as 1:2:1 at every pixel, with no
/// half-pixel shift that would bias blob centroids. Edges are clamped.
pub(crate) fn to_gray(src: &[u8], dst: &mut [u8], width: usize) {
    let height = src.len() / width;
    for (y, out) in dst.chunks_exact_mut(width).enumerate() {
        let row = |y: usize| &src[y * width..][..width];
        let (up, mid, down) = (
            row(y.saturating_sub(1)),
            row(y),
            row((y + 1).min(height - 1)),
        );
        let column = |x: usize| u16::from(up[x]) + 2 * u16::from(mid[x]) + u16::from(down[x]);
        let mut left = column(0);
        let mut centre = left;
        for (x, px) in out.iter_mut().enumerate() {
            let right = column((x + 1).min(width - 1));
            *px = ((left + 2 * centre + right + 8) / 16) as u8;
            left = centre;
            centre = right;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mosaic_of_flat_colour_is_flat() {
        // GRBG with R=200, G=100, B=40 -> (200 + 2*100 + 40) / 4 = 110.
        let src: Vec<u8> = (0..64)
            .map(|i| match (i / 8 % 2, i % 2) {
                (0, 0) | (1, 1) => 100,
                (0, 1) => 200,
                _ => 40,
            })
            .collect();
        let mut dst = vec![0; 64];
        to_gray(&src, &mut dst, 8);
        for y in 1..7 {
            assert!(dst[y * 8 + 1..y * 8 + 7].iter().all(|&v| v == 110));
        }
    }

    #[test]
    fn spot_stays_centred() {
        let mut src = vec![0; 49];
        src[3 * 7 + 3] = 160;
        let mut dst = vec![0; 49];
        to_gray(&src, &mut dst, 7);
        assert_eq!(dst[3 * 7 + 3], 40);
        assert_eq!(dst[3 * 7 + 2], dst[3 * 7 + 4]);
        assert_eq!(dst[2 * 7 + 3], dst[4 * 7 + 3]);
    }
}

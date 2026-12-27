use std::borrow::Cow;
use std::time::Duration;

use serde::Serialize;

use super::preview::encode_rgba_jpeg;
use super::protocol::APP_KIND_SHOT;

pub const MAX_SHOT: usize = 700 * 1024;
pub const PART_GAP: Duration = Duration::from_millis(50);
pub const WAIT: Duration = Duration::from_secs(3);
const PART: usize = 200 * 1024;
const QUALITIES: [u8; 3] = [85, 70, 55];
const BLACK: u8 = 3;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
}

#[derive(Serialize)]
pub struct PictureInfo {
    width: u32,
    height: u32,
    bytes: usize,
    parts: usize,
}

impl Picture {
    pub fn of(width: u32, height: u32, rgba: &[u8], cap: usize) -> Option<Self> {
        if is_black(rgba) {
            return None;
        }
        let (mut width, mut height, mut rgba) = (width, height, Cow::Borrowed(rgba));
        loop {
            if let Some(jpeg) =
                QUALITIES.into_iter().find_map(|q| encode_rgba_jpeg(width, height, &rgba, q).filter(|j| j.len() <= cap))
            {
                return Some(Self { width, height, jpeg });
            }
            if width < 2 || height < 2 {
                return None;
            }
            rgba = Cow::Owned(halved(width, height, &rgba));
            (width, height) = (width / 2, height / 2);
        }
    }

    pub fn info(&self) -> PictureInfo {
        PictureInfo {
            width: self.width,
            height: self.height,
            bytes: self.jpeg.len(),
            parts: self.jpeg.chunks(PART).len(),
        }
    }

    pub fn parts(&self, req_id: u32) -> Vec<Vec<u8>> {
        let parts = self.jpeg.chunks(PART).len() as u16;
        (0u16..)
            .zip(self.jpeg.chunks(PART))
            .map(|(part, bytes)| {
                [&[APP_KIND_SHOT][..], &req_id.to_le_bytes(), &part.to_le_bytes(), &parts.to_le_bytes(), bytes].concat()
            })
            .collect()
    }
}

fn is_black(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().all(|p| p[..3].iter().all(|&c| c <= BLACK))
}

fn halved(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let (row, w, h) = (width as usize * 4, width as usize / 2, height as usize / 2);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let at = y * 2 * row + x * 8;
            for c in 0..4 {
                let sum: u16 = [at, at + 4, at + row, at + row + 4].into_iter().map(|i| u16::from(rgba[i + c])).sum();
                out.push((sum / 4) as u8);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::preview::tests::noise;

    #[test]
    fn a_picture_loses_quality_first_and_then_size_until_it_fits() {
        let rgba = noise(400, 300);
        let size = |w, h, rgba: &[u8], q| encode_rgba_jpeg(w, h, rgba, q).unwrap().len();
        let made = |cap| Picture::of(400, 300, &rgba, cap).unwrap();
        let (best, worst) = (size(400, 300, &rgba, 85), size(400, 300, &rgba, 55));
        assert_eq!((made(best).width, made(best).jpeg.len()), (400, best));
        assert_eq!((made(worst).width, made(worst).jpeg.len()), (400, worst));
        let small = made(worst - 1);
        assert_eq!((small.width, small.height), (200, 150));
        assert!(small.jpeg.len() < worst);
        assert!(Picture::of(400, 300, &rgba, 10).is_none());
    }

    #[test]
    fn a_4k_picture_of_noise_fits_the_cap() {
        let picture = Picture::of(3840, 2160, &noise(3840, 2160), MAX_SHOT).unwrap();
        assert!(picture.jpeg.len() <= MAX_SHOT);
        assert_eq!(picture.width * 2160, picture.height * 3840);
    }

    #[test]
    fn a_black_window_is_no_picture() {
        assert!(Picture::of(64, 48, &[0, 1, 2, 255].repeat(64 * 48), MAX_SHOT).is_none());
        let mut one_bright_dot = [0, 0, 0, 255].repeat(64 * 48);
        one_bright_dot[0] = 200;
        assert!(Picture::of(64, 48, &one_bright_dot, MAX_SHOT).is_some());
    }

    #[test]
    fn halving_averages_and_drops_an_odd_edge() {
        let px = |v: u8| [v, v, v, 255];
        let rgba = [px(0), px(10), px(99), px(20), px(30), px(99), px(99), px(99), px(99)].concat();
        assert_eq!(halved(3, 3, &rgba), px(15));
    }

    #[test]
    fn parts_carry_the_request_their_place_and_every_byte() {
        let picture = Picture { width: 1, height: 1, jpeg: (0..PART * 2 + 5).map(|i| i as u8).collect() };
        let parts = picture.parts(0x0102_0304);
        assert_eq!((parts.len(), picture.info().parts, picture.info().bytes), (3, 3, PART * 2 + 5));
        assert_eq!(parts[2][..9], [APP_KIND_SHOT, 4, 3, 2, 1, 2, 0, 3, 0]);
        assert_eq!(parts.iter().flat_map(|p| p[9..].to_vec()).collect::<Vec<_>>(), picture.jpeg);
        assert!(parts.iter().all(|p| crate::remote::fits_frame(p.len())));
    }
}

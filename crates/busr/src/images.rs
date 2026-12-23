//! 실행 파일에 넣는 이미지 (DBR D051, DBR D052). 아이콘은 `assets/make_icons.py`로 만든다.

/// 창 아이콘 (원본 `ICON_B64`와 같은 그림, 512px)
pub const WINDOW_ICON: &[u8] = include_bytes!("../../../assets/bus.png");

/// 지도 버스 아이콘: 일반·저상, 화면 배율 1·2에 쓰는 32·64px
pub const BUS: [&[u8]; 2] = [
    include_bytes!("../../../assets/bus_32.png"),
    include_bytes!("../../../assets/bus_64.png"),
];
pub const BUS_LOW: [&[u8]; 2] = [
    include_bytes!("../../../assets/bus_low_32.png"),
    include_bytes!("../../../assets/bus_low_64.png"),
];

/// 공공누리 마크 (원본 `GG_IMG_B64`, 335x129)
pub const KOGL: &[u8] = include_bytes!("../../../assets/kogl.png");

#[cfg(test)]
mod tests {
    use super::*;

    fn png_size(png: &[u8]) -> (u32, u32) {
        let image = eframe::icon_data::from_png_bytes(png).expect("png");
        (image.width, image.height)
    }

    #[test]
    fn images_decode_at_their_sizes() {
        assert_eq!(png_size(WINDOW_ICON), (512, 512));
        for (i, n) in [32, 64].into_iter().enumerate() {
            assert_eq!(png_size(BUS[i]), (n, n));
            assert_eq!(png_size(BUS_LOW[i]), (n, n));
            assert_ne!(BUS[i], BUS_LOW[i]);
        }
        assert_eq!(png_size(KOGL), (335, 129));
    }
}

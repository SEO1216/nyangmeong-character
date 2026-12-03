//! 가방 끈 레이어 : 정면 백팩의 가슴 끈(4칸 굵기)이 `item_layer`에서 지워지지 않는지 (M16)
//!
//! 합성 그림(실제 캐릭터 아님). 원본 `app/character/bake.py:item_layer`와 같은 계산

use nyangmeong_character::bake::{self, Sprite};
use nyangmeong_character::pil::Img;

const TAN: [u8; 4] = [230, 170, 110, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const NAVY: [u8; 4] = [40, 50, 110, 255];

fn fill(img: &mut Img, x1: usize, y1: usize, x2: usize, y2: usize, px: [u8; 4]) {
    for y in y1..y2 {
        for x in x1..x2 {
            let at = (y * img.width + x) * 4;
            img.data[at..at + 4].copy_from_slice(&px);
        }
    }
}

fn outlined(img: &mut Img, x1: usize, y1: usize, x2: usize, y2: usize, px: [u8; 4]) {
    fill(img, x1, y1, x2, y2, BLACK);
    fill(img, x1 + 2, y1 + 2, x2 - 2, y2 - 2, px);
}

#[test]
fn front_backpack_chest_strap_stays_in_layer() {
    let mut bare = Img::transparent(80, 80);
    outlined(&mut bare, 20, 10, 60, 70, TAN);
    let mut worn = bare.clone();
    // 몸 양옆으로 나온 가방
    outlined(&mut worn, 10, 30, 24, 60, NAVY);
    outlined(&mut worn, 56, 30, 70, 60, NAVY);
    // 가슴을 가로지르는 끈 : 위아래 외곽선 1칸, 가운데 4칸
    fill(&mut worn, 24, 40, 56, 41, BLACK);
    fill(&mut worn, 24, 41, 56, 45, NAVY);
    fill(&mut worn, 24, 45, 56, 46, BLACK);

    let layer = bake::item_layer(
        &bare,
        &Sprite {
            image: worn,
            x: 0,
            y: 0,
        },
        false,
    )
    .expect("가방 레이어가 있다");
    let at = |x: i64, y: i64| {
        let (lx, ly) = ((x - layer.x) as usize, (y - layer.y) as usize);
        let i = (ly * layer.image.width + lx) * 4;
        [
            layer.image.data[i],
            layer.image.data[i + 1],
            layer.image.data[i + 2],
            layer.image.data[i + 3],
        ]
    };
    // 끈 가운데와 양옆 가방이 레이어에 남음
    assert_eq!(at(40, 43), NAVY);
    assert_eq!(at(30, 42), NAVY);
    assert_eq!(at(16, 45), NAVY);
    assert_eq!(at(63, 45), NAVY);
}

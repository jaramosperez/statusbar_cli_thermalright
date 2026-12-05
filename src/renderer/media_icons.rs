//! 14×14 pixel-art icons for the media services, drawn next to the app name.
//! Original drawings (simplified marks, not the services' artwork files).

use image::RgbImage;

use crate::renderer::pixels::Color;

pub const ICON_SIZE: usize = 14;

/// One character per pixel; `.` is transparent, other characters map to `colors`.
pub struct Icon {
    pub rows: [&'static str; ICON_SIZE],
    pub colors: &'static [(char, Color)],
}

impl Icon {
    pub fn color(&self, c: char) -> Option<Color> {
        self.colors.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)
    }

    pub fn draw(&self, img: &mut RgbImage, x: i32, y: i32) {
        for (dy, row) in self.rows.iter().enumerate() {
            for (dx, ch) in row.chars().enumerate() {
                let (px, py) = (x + dx as i32, y + dy as i32);
                if px < 0 || py < 0 || px >= img.width() as i32 || py >= img.height() as i32 {
                    continue;
                }
                if let Some(c) = self.color(ch) {
                    img.put_pixel(px as u32, py as u32, image::Rgb(c));
                }
            }
        }
    }
}

const SPOTIFY: Icon = Icon {
    rows: [
        "....gggggg....",
        "..gggggggggg..",
        ".gggggggggggg.",
        ".gkkkkkkkkkgg.",
        "gggggggggggkgg",
        "ggkkkkkkkkgggg",
        "ggggggggggkggg",
        "gggkkkkkkggggg",
        "gggggggggkgggg",
        "gggggggggggggg",
        ".gggggggggggg.",
        ".gggggggggggg.",
        "..gggggggggg..",
        "....gggggg....",
    ],
    colors: &[('g', [30, 215, 96]), ('k', [18, 18, 18])],
};

const AMAZON_MUSIC: Icon = Icon {
    rows: [
        "..cccccccccc..",
        ".cccccccccccc.",
        "cccccccwwccccc",
        "cccccccwwwwccc",
        "cccccccwccwccc",
        "cccccccwcccccc",
        "cccccwwwcccccc",
        "ccccwwwwcccccc",
        "cccccwwccccbbc",
        "cbccccccccccbc",
        "ccbbccccccbbcc",
        "ccccbbbbbbcccc",
        ".cccccccccccc.",
        "..cccccccccc..",
    ],
    colors: &[
        ('c', [37, 209, 218]),
        ('w', [255, 255, 255]),
        ('b', [20, 40, 70]),
    ],
};

const YOUTUBE: Icon = Icon {
    rows: [
        "..............",
        "..............",
        "..rrrrrrrrrr..",
        ".rrrrrrrrrrrr.",
        ".rrrrrwrrrrrr.",
        ".rrrrrwwrrrrr.",
        ".rrrrrwwwrrrr.",
        ".rrrrrwwwwrrr.",
        ".rrrrrwwwrrrr.",
        ".rrrrrwwrrrrr.",
        ".rrrrrwrrrrrr.",
        "..rrrrrrrrrr..",
        "..............",
        "..............",
    ],
    colors: &[('r', [255, 0, 0]), ('w', [255, 255, 255])],
};

const EDGE: Icon = Icon {
    rows: [
        "....bbbbbb....",
        "..bbbbbbbbbb..",
        ".bbbbbbbbbbbb.",
        ".bbbb....bbbb.",
        "bbb.......bbbb",
        "bb...gggg..bbb",
        "bb..gggggg.bbb",
        "gg..gg..gg.bbb",
        "gg..gg.....bbb",
        "ggg.gggg..gbbb",
        ".ggg.ggggggbb.",
        ".gggg.gggggg..",
        "..ggggg.ggg...",
        "....ggggg.....",
    ],
    colors: &[('b', [0, 120, 212]), ('g', [51, 200, 120])],
};

const CHROME: Icon = Icon {
    rows: [
        "....rrrrrr....",
        "..rrrrrrrrrr..",
        ".rrrrrrrrrrrr.",
        ".grrrwwwwrrry.",
        "gggwwbbbbwwyyy",
        "ggwbbbbbbbbwyy",
        "ggwbbbbbbbbwyy",
        "ggwbbbbbbbbwyy",
        "ggwbbbbbbbbwyy",
        "gggwwbbbbwwyyy",
        ".gggwwwwwwyyy.",
        ".gggggyyyyyyy.",
        "..ggggyyyyyy..",
        "....ggyyyy....",
    ],
    colors: &[
        ('r', [219, 68, 55]),
        ('y', [244, 180, 0]),
        ('g', [15, 157, 88]),
        ('w', [255, 255, 255]),
        ('b', [66, 133, 244]),
    ],
};

const FIREFOX: Icon = Icon {
    rows: [
        "....oooooo....",
        "..oooooooooo..",
        ".oooyyyyyyooo.",
        ".ooyppppppyoo.",
        "ooyppppppppyoo",
        "ooypppppppppyo",
        "oyppppppppppyo",
        "oyppppppppppyo",
        "ooypppppppppyo",
        "ooyppppppppyoo",
        ".ooyppppppyoo.",
        ".oooyyyyyyooo.",
        "..oooooooooo..",
        "....oooooo....",
    ],
    colors: &[
        ('o', [255, 113, 57]),
        ('y', [255, 200, 60]),
        ('p', [120, 80, 200]),
    ],
};

const NOTE: Icon = Icon {
    rows: [
        "..............",
        "......mmmmmmm.",
        "......mmmmmmm.",
        "......m.....m.",
        "......m.....m.",
        "......m.....m.",
        "......m.....m.",
        "......m.....m.",
        "......m.....m.",
        "...mmmm..mmmm.",
        "..mmmmm.mmmmm.",
        "..mmmmm.mmmmm.",
        "...mmm...mmm..",
        "..............",
    ],
    colors: &[('m', [200, 200, 200])],
};

/// Icon for a media app label from `media::app_label`; a music note when unknown.
pub fn media_icon(app: &str) -> &'static Icon {
    match app {
        "Spotify" => &SPOTIFY,
        "Amazon Music" => &AMAZON_MUSIC,
        "YouTube" => &YOUTUBE,
        "Edge" => &EDGE,
        "Chrome" => &CHROME,
        "Firefox" => &FIREFOX,
        _ => &NOTE,
    }
}

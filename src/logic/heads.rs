//! The faces of players on the map, cut from their skins.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::logic::resources::texture::Image;

/// The skin's address in a profile's properties (a JSON array of `name` and `value`). Only
/// addresses of Mojang's texture server count.
pub fn skin_url(properties: &str) -> Option<String> {
    let properties: Value = serde_json::from_str(properties).ok()?;
    let textures = properties
        .as_array()?
        .iter()
        .find(|p| p["name"] == "textures")?;
    let json = STANDARD.decode(textures["value"].as_str()?).ok()?;
    let json: Value = serde_json::from_slice(&json).ok()?;
    let url = json["textures"]["SKIN"]["url"].as_str()?;
    let name = url
        .strip_prefix("http://textures.minecraft.net/texture/")
        .or_else(|| url.strip_prefix("https://textures.minecraft.net/texture/"))?;
    let is_hash =
        !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_hexdigit());
    is_hash.then(|| format!("https://textures.minecraft.net/texture/{name}"))
}

const SIZE: u32 = 48;

/// Draws the face of a skin with the hat a bit larger over it, as BlueMap does.
pub fn head(skin: &[u8]) -> Option<Vec<u8>> {
    let skin = Image::decode(skin)?;
    // Old skins are 64×32; both have the head at the same place.
    if skin.width != 64 || skin.height < 32 {
        return None;
    }
    let pixel = |x: u32, y: u32| {
        let at = ((y * skin.width + x) * 4) as usize;
        skin.rgba.get(at..at + 4)
    };
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let hat = pixel(40 + x * 8 / SIZE, 8 + y * 8 / SIZE)?;
            let is_face = (4..44).contains(&x) && (4..44).contains(&y);
            let face = if is_face {
                pixel(8 + (x - 4) / 5, 8 + (y - 4) / 5)?
            } else {
                &[0; 4]
            };
            // The hat over the face; the parts of a skin are either solid or not there.
            rgba.extend_from_slice(if hat[3] >= 128 { hat } else { face });
        }
    }
    Image {
        width: SIZE,
        height: SIZE,
        rgba,
    }
    .encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(url: &str) -> String {
        let value = STANDARD.encode(format!(r#"{{"textures":{{"SKIN":{{"url":"{url}"}}}}}}"#));
        format!(r#"[{{"name":"other","value":"x"}},{{"name":"textures","value":"{value}"}}]"#)
    }

    #[test]
    fn skins_only_come_from_mojang() {
        assert_eq!(
            skin_url(&properties("http://textures.minecraft.net/texture/0aF9")).as_deref(),
            Some("https://textures.minecraft.net/texture/0aF9"),
        );
        for bad in [
            "http://127.0.0.1/x",
            "http://textures.minecraft.net.evil.org/texture/00",
            "http://textures.minecraft.net/texture/../x",
            "http://textures.minecraft.net/texture/",
        ] {
            assert_eq!(skin_url(&properties(bad)), None, "{bad}");
        }
        for broken in ["", "[]", r#"[{"name":"textures","value":"?"}]"#, "{}"] {
            assert_eq!(skin_url(broken), None, "{broken}");
        }
    }

    #[test]
    fn heads_show_the_face_with_its_hat() {
        let mut skin = Image {
            width: 64,
            height: 64,
            rgba: vec![0; 64 * 64 * 4],
        };
        let mut paint = |x: u32, y: u32, color: [u8; 4]| {
            let at = ((y * 64 + x) * 4) as usize;
            skin.rgba[at..at + 4].copy_from_slice(&color);
        };
        for i in 0..64 {
            paint(8 + i % 8, 8 + i / 8, [200, 150, 100, 255]);
        }
        paint(40, 8, [255, 0, 0, 255]);
        let head = Image::decode(&head(&skin.encode().unwrap()).unwrap()).unwrap();
        let at = |x: u32, y: u32| &head.rgba[((y * 48 + x) * 4) as usize..][..4];
        assert_eq!((head.width, head.height), (48, 48));
        assert_eq!(at(0, 0), [255, 0, 0, 255]);
        assert_eq!(at(20, 20), [200, 150, 100, 255]);
        assert_eq!(at(47, 20), [0; 4]);
    }

    #[test]
    fn pictures_that_are_no_skins_are_refused() {
        let small = Image {
            width: 16,
            height: 16,
            rgba: vec![0; 1024],
        };
        assert!(head(&small.encode().unwrap()).is_none());
        assert!(head(b"no picture").is_none());
    }
}

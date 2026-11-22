//! Window input shared by platform backends. Coordinates refer to the delivered image.
use serde_json::Value;

pub const VERSION: u32 = 2;

#[derive(Debug, PartialEq)]
pub enum ClickTarget<'a> {
    Element(&'a str),
    Pixel { image: &'a str, x: i32, y: i32 },
}

impl<'a> ClickTarget<'a> {
    pub fn parse(params: &'a Value) -> Result<Self, &'static str> {
        let pixel = |n: &Value| n.as_u64().and_then(|n| i32::try_from(n).ok());
        match (params.get("elementId"), params.get("screenshotId"), params.get("point")) {
            (Some(Value::String(id)), None, None) if !id.is_empty() => Ok(Self::Element(id)),
            (None, Some(Value::String(image)), Some(point)) if !image.is_empty() => {
                let x = point.get("x").and_then(pixel).ok_or("expected an image pixel x")?;
                let y = point.get("y").and_then(pixel).ok_or("expected an image pixel y")?;
                Ok(Self::Pixel { image, x, y })
            }
            _ => Err("choose one elementId or a screenshotId with an image point"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_sdk_wire_examples() {
        let examples: Value = serde_json::from_str(include_str!(
            "../../../packages/core/test/window-wire.json"
        )).unwrap();
        assert_eq!(examples["capabilities"]["protocolVersion"], VERSION);
        assert_eq!(ClickTarget::parse(&examples["element"]), Ok(ClickTarget::Element("entry")));
        assert_eq!(ClickTarget::parse(&examples["pixel"]),
            Ok(ClickTarget::Pixel { image: "frame", x: 5, y: 2 }));
        for case in examples["invalid"].as_array().unwrap() {
            assert!(ClickTarget::parse(case).is_err(), "{case}");
        }
    }
}

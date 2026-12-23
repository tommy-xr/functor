use cgmath::Vector3;
use std::mem::{offset_of, size_of};

use super::vertex::{BuiltInVertexChannel, Vertex, VertexAttribute, VertexAttributeType};
use super::VertexPositionTextureLightmap;

/// A merged static model's vertex (52 B): the static layout, then a linear
/// colour the base is multiplied by, at `STATIC_COLOR_LOCATION`.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct VertexPositionTextureLightmapColor {
    pub base: VertexPositionTextureLightmap,
    pub color: Vector3<f32>,
}

/// `color`'s attribute location: its index in the layout.
pub const STATIC_COLOR_LOCATION: u32 = 4;

impl Vertex for VertexPositionTextureLightmapColor {
    fn get_total_size() -> usize {
        size_of::<VertexPositionTextureLightmapColor>()
    }

    fn get_vertex_attributes() -> Vec<VertexAttribute> {
        let mut attributes = VertexPositionTextureLightmap::get_vertex_attributes();
        attributes.push(VertexAttribute {
            attribute_type: VertexAttributeType::Float,
            attribute_channel: BuiltInVertexChannel::Color,
            offset: offset_of!(VertexPositionTextureLightmapColor, color),
            size: 3,
        });
        attributes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colour_follows_the_static_layout() {
        assert_eq!(VertexPositionTextureLightmapColor::get_total_size(), 52);
        let attributes = VertexPositionTextureLightmapColor::get_vertex_attributes();
        assert_eq!(attributes.len() as u32, STATIC_COLOR_LOCATION + 1);
        assert_eq!(attributes[STATIC_COLOR_LOCATION as usize].offset, 40);
    }
}

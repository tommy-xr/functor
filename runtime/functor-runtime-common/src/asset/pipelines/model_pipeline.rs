use std::borrow::Cow;
use std::collections::HashMap;

use cgmath::{vec2, vec3, vec4, Matrix4, Quaternion};
use gltf::{buffer::Source as BufferSource, image::Source as ImageSource};

use crate::animation::{Animation, AnimationChannel, AnimationProperty, AnimationValue, Keyframe};
use crate::model::{
    build_skeleton_from_skin, document_hierarchy, part_names, HierarchyNode, Model, ModelMesh,
    Skeleton,
};
use crate::render::VertexPositionTextureSkinned;
use crate::{
    asset::{AssetCache, AssetPipeline},
    geometry::IndexedMesh,
    texture::{Texture2D, TextureData, TextureOptions},
};

pub struct ModelPipeline;

impl ModelPipeline {
    /// Decode a model; without `images`, its textures are stand-ins (picking
    /// needs only the triangles, and images take longest).
    pub(crate) fn decode(&self, bytes: &[u8], images: bool) -> Model {
        let context = crate::asset::AssetPipelineContext {};
        // Unparseable bytes fall back to the empty model, never a panic:
        // asset hot-reload can catch a file mid-write, and the render thread
        // polls asset futures (a panic aborts the runtime). The next save
        // reloads it again.
        let (document, blob) = match parse(bytes) {
            Ok(parsed) => parsed,
            Err(e) => {
                eprintln!("[model] cannot parse glTF: {e}");
                return self.unloaded_asset(context);
            }
        };

        // Manually process buffers
        let mut buffers_data: Vec<&[u8]> = Vec::new();
        for buffer in document.buffers() {
            let data = match buffer.source() {
                BufferSource::Bin => match blob.as_deref() {
                    Some(blob) => blob,
                    None => {
                        eprintln!("[model] glTF buffer has no binary blob");
                        return self.unloaded_asset(context);
                    }
                },
                // External files are embedded by the loader (asset::gltf_externals); what reaches here
                // unresolved (e.g. a data URI) must not panic the render thread.
                BufferSource::Uri(uri) => {
                    eprintln!("[model] unresolved glTF buffer: {}", uri.chars().take(60).collect::<String>());
                    return self.unloaded_asset(context);
                }
            };
            buffers_data.push(data);
        }

        // Manually process images
        let mut images_data = Vec::new();
        for image in document.images() {
            let data = match image.source() {
                _ if !images => TextureData::solid_color([255; 4]),
                ImageSource::View { view, .. } => {
                    // Get data from buffer view
                    let buffer = buffers_data[view.buffer().index()];
                    let start = view.offset();
                    let end = start + view.length();
                    let buf = buffer[start..end].to_vec();
                    let maybe_image = image::load_from_memory(&buf);

                    if let Ok(image) = maybe_image {
                        TextureData::from_image(image)
                    } else {
                        TextureData::checkerboard_pattern(4, 4, [0, 255, 0, 255])
                    }
                }
                ImageSource::Uri { .. } => {
                    // Manually resolve the image data
                    TextureData::checkerboard_pattern(4, 4, [0, 0, 255, 255])
                }
            };
            images_data.push(data);
        }

        let mut meshes = Vec::new();

        let mut maybe_skeleton: Option<Skeleton> = None;

        // The full node hierarchy, so the skeleton can include ancestor
        // nodes above the skin root (see `build_skeleton_from_skin`).
        let hierarchy = document_hierarchy(&document);
        let parts = part_names(&document);

        for scene in document.scenes() {
            for node in scene.nodes() {
                process_node(
                    &node,
                    &buffers_data,
                    &images_data,
                    &hierarchy,
                    &parts,
                    &mut meshes,
                    &mut maybe_skeleton,
                );
            }
        }

        let animations = process_animations(&document, &buffers_data);

        let skeleton = maybe_skeleton.unwrap_or(Skeleton::empty());

        Model {
            meshes,
            skeleton,
            animations,
        }
    }
}

impl AssetPipeline<Model> for ModelPipeline {
    fn process(
        &self,
        bytes: Vec<u8>,
        _asset_cache: &AssetCache,
        _context: crate::asset::AssetPipelineContext,
    ) -> Model {
        self.decode(&bytes, true)
    }

    fn unloaded_asset(&self, _context: crate::asset::AssetPipelineContext) -> Model {
        Model {
            meshes: vec![],
            skeleton: Skeleton::empty(),
            animations: vec![],
        }
    }
}

/// The document, and a GLB's binary chunk still in `bytes`: `Gltf::from_slice`
/// copies it, which for a model full of textures takes longer than the rest.
fn parse(bytes: &[u8]) -> gltf::Result<(gltf::Document, Option<Cow<'_, [u8]>>)> {
    let (json, bin) = match bytes.starts_with(b"glTF") {
        true => {
            let glb = gltf::Glb::from_slice(bytes)?;
            (glb.json, glb.bin)
        }
        false => (bytes.into(), None),
    };
    let root = gltf::json::deserialize::from_slice(&json)?;
    Ok((gltf::Document::from_json(root)?, bin))
}

/// A primitive's glTF `COLOR_0` per vertex: linear RGBA (alpha 1 for an RGB
/// accessor), multiplied into the base colour. Empty when it has none.
fn vertex_colors(primitive: &gltf::Primitive, buffers: &[&[u8]]) -> Vec<[f32; 4]> {
    primitive
        .reader(|buffer| Some(buffers[buffer.index()]))
        .read_colors(0)
        .map(|colors| colors.into_rgba_f32().collect())
        .unwrap_or_default()
}

fn process_node(
    node: &gltf::Node,
    buffers: &[&[u8]],
    images: &[TextureData],
    hierarchy: &HashMap<usize, HierarchyNode>,
    parts: &HashMap<usize, String>,
    meshes: &mut Vec<ModelMesh>,
    maybe_skeleton: &mut Option<Skeleton>,
) {
    if let Some(mesh) = node.mesh() {
        let transform_array = node.transform().matrix();
        let transform = Matrix4::from(transform_array);
        let part = &parts[&node.index()];

        for primitive in mesh.primitives() {
            let reader = primitive.reader(|buffer| Some(buffers[buffer.index()]));

            let positions = reader
                .read_positions()
                .map(|v| v.collect::<Vec<_>>())
                .unwrap_or_default();

            let indices = reader
                .read_indices()
                .map(|v| v.into_u32().collect::<Vec<_>>())
                .unwrap_or_default();

            let tex_coords = reader
                .read_tex_coords(0)
                .map(|v| v.into_f32().collect::<Vec<_>>())
                .unwrap_or_default();

            let normals = reader
                .read_normals()
                .map(|v| v.collect::<Vec<_>>())
                .unwrap_or_default();

            // glTF `TANGENT` is a vec4 (xyz + bitangent-handedness w). Many
            // assets omit it (no normal map authored); we compute a fallback
            // below so the tangent frame is always present.
            let tangents = reader
                .read_tangents()
                .map(|v| v.collect::<Vec<_>>())
                .unwrap_or_default();

            let colors = vertex_colors(&primitive, buffers);

            let scale = 1.0;

            let joints = reader
                .read_joints(0)
                .map(|v| v.into_u16().collect::<Vec<_>>())
                .unwrap_or_default();

            let weights = reader
                .read_weights(0)
                .map(|v| v.into_f32().collect::<Vec<_>>())
                .unwrap_or_default();

            // Every vertex carries skinning attributes. Meshes without
            // JOINTS_0/WEIGHTS_0 get all their weight on joint 0, which the
            // renderer feeds an identity transform — truncating to the
            // shortest attribute list instead would leave the vertex buffer
            // empty while the index buffer still references it (GL reads out
            // of bounds: a segfault natively, GL_INVALID_OPERATION on WebGL).
            let mut vertices: Vec<VertexPositionTextureSkinned> = (0..positions.len())
                .map(|i| {
                    let uv = tex_coords.get(i).copied().unwrap_or([0.0, 0.0]);
                    let joint = joints.get(i).copied().unwrap_or([0, 0, 0, 0]);
                    let weight = weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                    // glTF authors normals Y-up (our convention), so no axis
                    // conversion. Meshes without NORMAL fall back to +Y — the
                    // sample assets all provide normals.
                    let normal = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                    // Use the glTF tangent when present; otherwise a zeroed
                    // placeholder that `compute_tangents` overwrites below.
                    let tangent = tangents.get(i).copied().unwrap_or([0.0, 0.0, 0.0, 0.0]);
                    VertexPositionTextureSkinned {
                        position: vec3(
                            positions[i][0] * scale,
                            positions[i][1] * scale,
                            positions[i][2] * scale,
                        ),
                        uv: vec2(uv[0], uv[1]),
                        normal: vec3(normal[0], normal[1], normal[2]),
                        tangent: vec4(tangent[0], tangent[1], tangent[2], tangent[3]),
                        joint_indices: vec4(
                            joint[0] as f32,
                            joint[1] as f32,
                            joint[2] as f32,
                            joint[3] as f32,
                        ),
                        weights: vec4(weight[0], weight[1], weight[2], weight[3]),
                        color: colors.get(i).copied().unwrap_or([1.0; 4]).into(),
                    }
                })
                .collect();

            // Fallback: derive tangents from positions/uvs/normals when the
            // mesh didn't carry a `TANGENT` attribute (the common case for the
            // sample assets), so normal mapping + the tangent debug view work.
            if tangents.is_empty() {
                crate::geometry::compute_tangents(&mut vertices, &indices);
            }

            // Parse material
            let material = primitive.material();

            let (base_color_texture, base_color_factor) =
                if let Some(specular_glossiness_material) = material.pbr_specular_glossiness() {
                    (
                        specular_glossiness_material.diffuse_texture(),
                        specular_glossiness_material.diffuse_factor(),
                    )
                } else {
                    let material = material.pbr_metallic_roughness();
                    (material.base_color_texture(), material.base_color_factor())
                };

            let texture = if let Some(texture) = base_color_texture {
                let texture_info = texture.texture();
                let source = texture_info.source();
                let image = &images[source.index()];

                let texture_data = image.clone();
                // glTF base-color images are sRGB-encoded (per spec): sRGB
                // storage, hardware decode.
                Texture2D::init_from_data(
                    texture_data,
                    TextureOptions {
                        srgb: true,
                        ..TextureOptions::default()
                    },
                )
            } else {
                // No texture: glTF defines the color as the base color factor
                // alone, so sample a 1x1 solid of it (untextured materials —
                // e.g. Xbot.glb, HVGirl.glb — are flat factor colors).
                //
                // Factors are LINEAR per the glTF spec, and this solid uploads
                // into an sRGB texture the hardware will decode — so encode
                // each channel to sRGB first; the decode then reproduces the
                // linear factor (alpha stays raw: coverage, not color).
                let to_u8 = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                let encode = |c: f32| to_u8(crate::color_space::linear_to_srgb(c.clamp(0.0, 1.0)));
                let data = TextureData::solid_color([
                    encode(base_color_factor[0]),
                    encode(base_color_factor[1]),
                    encode(base_color_factor[2]),
                    to_u8(base_color_factor[3]),
                ]);
                Texture2D::init_from_data(
                    data,
                    TextureOptions {
                        srgb: true,
                        ..TextureOptions::default()
                    },
                )
            };

            let bounds = crate::scene3d::MeshBounds::of(&vertices);
            let mesh = IndexedMesh::create(vertices, indices);
            let model_mesh = ModelMesh {
                mesh,
                bounds,
                base_color_texture: texture,
                texture: None,
                unlit: false,
                layer: None,
                transform,
                part: part.clone(),
            };

            meshes.push(model_mesh);
        }
    }

    // Process skinning data
    if let Some(skin) = node.skin() {
        let reader = skin.reader(|buffer| Some(buffers[buffer.index()]));

        let inverse_bind_matrices = reader
            .read_inverse_bind_matrices()
            .map(|v| {
                v.map(|mat_array| Matrix4::from(mat_array))
                    .collect::<Vec<Matrix4<f32>>>()
            })
            .unwrap_or_default();

        let joint_node_indices = skin.joints().map(|j| j.index()).collect::<Vec<_>>();

        // NOTE: multiple skins still last-wins into the single model skeleton.
        *maybe_skeleton = Some(build_skeleton_from_skin(
            inverse_bind_matrices,
            &joint_node_indices,
            hierarchy,
        ));
    }

    for child in node.children() {
        process_node(&child, buffers, images, hierarchy, parts, meshes, maybe_skeleton);
    }
}

fn process_animations(document: &gltf::Document, buffers: &[&[u8]]) -> Vec<Animation> {
    let mut animations = Vec::new();
    // Load animations
    // From: https://whoisryosuke.com/blog/2022/importing-gltf-with-wgpu-and-rust
    for animation in document.animations() {
        let animation_name = animation.name().unwrap_or("Unnamed Animation").to_owned();
        let mut channels = Vec::new();
        let mut max_time = 0.0;

        for channel in animation.channels() {
            // TODO: Proper interpolation
            //let sampler = channel.sampler();
            let target = channel.target();
            let node_index = target.node().index();
            let property = match target.property() {
                gltf::animation::Property::Translation => AnimationProperty::Translation,
                gltf::animation::Property::Rotation => AnimationProperty::Rotation,
                gltf::animation::Property::Scale => AnimationProperty::Scale,
                gltf::animation::Property::MorphTargetWeights => AnimationProperty::Weights,
            };

            let reader = channel.reader(|buffer| Some(buffers[buffer.index()]));

            let input_times: Vec<f32> = reader
                .read_inputs()
                .expect("Failed to read animation input")
                .collect();

            let output_values = reader
                .read_outputs()
                .expect("Failed to read animation output");

            let mut keyframes = Vec::new();
            max_time = input_times
                .iter()
                .cloned()
                .fold(max_time, |a: f32, b: f32| a.max(b));

            match output_values {
                gltf::animation::util::ReadOutputs::Translations(translations) => {
                    for (i, translation) in translations.enumerate() {
                        let time = input_times[i];
                        keyframes.push(Keyframe {
                            time,
                            value: AnimationValue::Translation(vec3(
                                translation[0],
                                translation[1],
                                translation[2],
                            )),
                        });
                    }
                }
                gltf::animation::util::ReadOutputs::Rotations(rotations) => {
                    for (i, rotation) in rotations.into_f32().enumerate() {
                        let time = input_times[i];
                        keyframes.push(Keyframe {
                            time,
                            // TODO: Does w come first or last?
                            value: AnimationValue::Rotation(Quaternion {
                                v: vec3(rotation[0], rotation[1], rotation[2]),
                                s: rotation[3],
                            }),
                        });
                    }
                }
                gltf::animation::util::ReadOutputs::Scales(scales) => {
                    for (i, scale) in scales.enumerate() {
                        let time = input_times[i];
                        keyframes.push(Keyframe {
                            time,
                            value: AnimationValue::Scale(vec3(scale[0], scale[1], scale[2])),
                        });
                    }
                }
                gltf::animation::util::ReadOutputs::MorphTargetWeights(_weights) => {
                    // TODO: morph target weights are not yet applied.
                    // for (i, weight) in weights.enumerate() {
                    //     let time = input_times[i];
                    //     keyframes.push(Keyframe {
                    //         time,
                    //         value: AnimationValue::Weights(weight.to_vec()),
                    //     });
                    // }
                }
            }

            channels.push(AnimationChannel {
                target_node_index: node_index,
                target_property: property,
                keyframes,
                // TODO:
                //interpolation,
            });
        }

        animations.push(Animation {
            name: animation_name,
            channels,
            duration: max_time,
        });
    }
    // panic!("animations");
    animations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetPipelineContext;

    // A part is a mesh node with all its primitives, named per `part_names`.
    #[test]
    fn meshes_carry_their_part() {
        use crate::model::test_glb::{glb, TestNode};
        let model = ModelPipeline.process(
            glb(
                &[
                    TestNode::named("Body").boxes(&[([0.0; 3], [1.0; 3]), ([2.0; 3], [3.0; 3])]),
                    TestNode::named("Body"),
                    TestNode::unnamed(),
                ],
                true,
            ),
            &AssetCache::new(),
            AssetPipelineContext {},
        );
        let parts: Vec<&str> = model.meshes.iter().map(|mesh| mesh.part.as_str()).collect();
        assert_eq!(parts, ["Body", "Body", "Body_2", "mesh"]);
        assert!(model.skeleton.get_joint_count() > 0, "skinned");
    }

    #[test]
    fn color_0_is_read_per_vertex() {
        use crate::model::test_glb::{glb, TestNode};
        let colors = |node: TestNode| {
            let gltf = gltf::Gltf::from_slice(&glb(&[node], false)).unwrap();
            let buffers = [gltf.blob.as_deref().unwrap()];
            let primitive = gltf.document.meshes().next().unwrap().primitives().next().unwrap();
            vertex_colors(&primitive, &buffers)
        };
        assert_eq!(
            colors(TestNode::unnamed().color([1.0, 0.5, 0.0, 1.0])),
            vec![[1.0, 0.5, 0.0, 1.0]; 24]
        );
        assert!(colors(TestNode::unnamed()).is_empty());
    }

    // Unparseable bytes must become the empty model, not a panic (asset
    // hot-reload can catch a .glb mid-write; the render thread polls asset
    // futures — a panic aborts the runtime).
    #[test]
    fn corrupt_glb_falls_back_instead_of_panicking() {
        let model = ModelPipeline.process(
            b"<html>not a model</html>".to_vec(),
            &AssetCache::new(),
            AssetPipelineContext {},
        );
        assert!(model.meshes.is_empty());
    }

    /// A GLB cut short, one whose buffer has no binary chunk, and JSON that
    /// names its binary chunk with none to have.
    #[test]
    fn a_glb_missing_parts_falls_back() {
        use crate::model::test_glb::{glb, TestNode};
        let whole = glb(&[TestNode::unnamed()], false);
        assert_eq!(ModelPipeline.decode(&whole, false).meshes.len(), 1);
        let json_end = 20 + u32::from_le_bytes(whole[12..16].try_into().unwrap()) as usize;
        let mut no_bin = whole[..json_end].to_vec();
        no_bin[8..12].copy_from_slice(&(json_end as u32).to_le_bytes());
        for bytes in [&whole[..10], &whole[..whole.len() / 2], &no_bin, &whole[20..json_end]] {
            assert!(ModelPipeline.decode(bytes, false).meshes.is_empty());
        }
    }
}

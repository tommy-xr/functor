use cgmath::{vec4, Vector4};
use glow::HasContext;
use serde::{Deserialize, Serialize};

use crate::{
    material::{
        BasicMaterial, ColorMaterial, EmissiveMaterial, LitMaterial, Material, ReflectionMaterial,
    },
    texture::RuntimeTexture,
    RenderContext, SceneContext, TextureDescription,
};

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// Texture filtering selected by a lowered sprite image.
///
/// This lives in the serializable material description rather than GPU state
/// so native/web frames and extrapolation copies carry the same sampling
/// choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpriteSampling {
    Linear,
    Nearest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MaterialDescription {
    #[serde(
        serialize_with = "serialize_vec4",
        deserialize_with = "deserialize_vec4"
    )]
    Color(Vector4<f32>),
    Texture(TextureDescription),
    /// A self-lit surface: a constant `color`, optionally modulated by a texture
    /// (neon signage). Rendered fullbright — unaffected by lighting.
    Emissive {
        #[serde(
            serialize_with = "serialize_vec4",
            deserialize_with = "deserialize_vec4"
        )]
        color: Vector4<f32>,
        texture: Option<TextureDescription>,
    },
    /// A diffuse-lit surface: albedo `color` (optionally modulated by a texture)
    /// shaded by the frame's lights (Lambert + specular), optionally with a
    /// tangent-space `normal_map` perturbing the surface normal.
    /// `world_tile`: the texture is box-mapped by world position, one repeat
    /// every that many metres, instead of read at the mesh's UVs.
    Lit {
        #[serde(
            serialize_with = "serialize_vec4",
            deserialize_with = "deserialize_vec4"
        )]
        color: Vector4<f32>,
        texture: Option<TextureDescription>,
        #[serde(default)]
        normal_map: Option<TextureDescription>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        world_tile: Option<f32>,
        /// How far the lit shading mixes toward the unlit albedo, 0–1: only
        /// a `Scene.instancedPaint` copy's paint sets it.
        #[serde(default, skip_serializing_if = "is_zero")]
        glow: f32,
    },
    /// A fullbright sprite image. `source_pixels`, when present, is a
    /// top-left-origin `[x, y, width, height]` rectangle in the source image.
    SpriteTexture {
        #[serde(
            serialize_with = "serialize_vec4",
            deserialize_with = "deserialize_vec4"
        )]
        color: Vector4<f32>,
        texture: TextureDescription,
        source_pixels: Option<[f32; 4]>,
        sampling: SpriteSampling,
    },
    /// Multiplies what is already drawn by `color` × the texture at the
    /// mesh's UVs: tint, dirt, grime. Unlit; it can only darken. See
    /// [`BlendMode`].
    Multiply {
        #[serde(
            serialize_with = "serialize_vec4",
            deserialize_with = "deserialize_vec4"
        )]
        color: Vector4<f32>,
        texture: Option<TextureDescription>,
    },
    /// Adds `color` × the texture at the mesh's UVs to what is already drawn:
    /// sheen, glow, flashes. It can only brighten.
    /// With `fresnel` (Schlick's `base`), it adds `color` × the sky reflected
    /// at the view angle × `base + (1 − base)(1 − |n·v|)⁵`: near clear head-on,
    /// reflective at grazing angles. See [`BlendMode`].
    Additive {
        #[serde(
            serialize_with = "serialize_vec4",
            deserialize_with = "deserialize_vec4"
        )]
        color: Vector4<f32>,
        fresnel: Option<f32>,
        /// Never set together with `fresnel`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        texture: Option<TextureDescription>,
    },
}

impl MaterialDescription {
    /// Whether it samples a render target's texture.
    pub fn samples_render_target(&self) -> bool {
        use MaterialDescription::*;
        let target = |t: &TextureDescription| matches!(t, TextureDescription::RenderTarget(_));
        match self {
            Color(_) => false,
            Texture(texture) | SpriteTexture { texture, .. } => target(texture),
            Emissive { texture, .. } | Multiply { texture, .. } | Additive { texture, .. } => {
                texture.as_ref().is_some_and(target)
            }
            Lit { texture, normal_map, .. } => texture.iter().chain(normal_map).any(target),
        }
    }
}

/// How a blend material composes onto what is already drawn. Both are
/// order-independent (`dst × src` and `dst + src` commute), so they need no
/// sorting: after the opaque scene and the sky, every visible `Multiply`
/// draws, then every `Additive`, in scene order, with depth testing on and
/// depth writes off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Multiply,
    Additive,
}

/// The blend passes, in drawing order.
pub(crate) const BLEND_MODES: [BlendMode; 2] = [BlendMode::Multiply, BlendMode::Additive];

impl MaterialDescription {
    /// The material's blend mode, if it composes instead of covering.
    pub fn blend_mode(&self) -> Option<BlendMode> {
        match self {
            MaterialDescription::Multiply { .. } => Some(BlendMode::Multiply),
            MaterialDescription::Additive { .. } => Some(BlendMode::Additive),
            _ => None,
        }
    }
}

impl MaterialDescription {
    // TODO: Use color type
    pub fn color(r: f32, g: f32, b: f32, a: f32) -> MaterialDescription {
        MaterialDescription::Color(vec4(r, g, b, a))
    }

    pub fn texture(tex: TextureDescription) -> MaterialDescription {
        MaterialDescription::Texture(tex)
    }

    /// The material's CONSTANT color alpha, when it has a color channel at all
    /// (a bare `Texture` does not — its opacity lives in the image). The 3D
    /// forward pass reads this to decide whether a subtree needs blending; a
    /// texture's per-texel alpha is deliberately not consulted, since that
    /// would mean blending every textured surface.
    pub fn color_alpha(&self) -> Option<f32> {
        self.constant_color().map(|color| color.w)
    }

    /// The material's constant colour (sRGB, as authored) — also what a text
    /// leaf inside it takes. Blend materials compose by their own pass and
    /// have none.
    pub fn constant_color(&self) -> Option<Vector4<f32>> {
        match self {
            MaterialDescription::Color(color)
            | MaterialDescription::Emissive { color, .. }
            | MaterialDescription::Lit { color, .. }
            | MaterialDescription::SpriteTexture { color, .. } => Some(*color),
            MaterialDescription::Texture(_)
            | MaterialDescription::Multiply { .. }
            | MaterialDescription::Additive { .. } => None,
        }
    }

    /// A solid self-lit color (neon / UI), no texture.
    pub fn emissive(r: f32, g: f32, b: f32, a: f32) -> MaterialDescription {
        MaterialDescription::Emissive {
            color: vec4(r, g, b, a),
            texture: None,
        }
    }

    /// A self-lit texture, emitted at full brightness (white tint).
    pub fn emissive_texture(tex: TextureDescription) -> MaterialDescription {
        MaterialDescription::Emissive {
            color: vec4(1.0, 1.0, 1.0, 1.0),
            texture: Some(tex),
        }
    }

    /// A fullbright sprite texture with optional atlas source pixels and an
    /// explicit sampling mode.
    pub fn sprite_texture_tinted(
        tex: TextureDescription,
        source_pixels: Option<[f32; 4]>,
        sampling: SpriteSampling,
        r: f32,
        g: f32,
        b: f32,
        a: f32,
    ) -> MaterialDescription {
        MaterialDescription::SpriteTexture {
            color: vec4(r, g, b, a),
            texture: tex,
            source_pixels,
            sampling,
        }
    }

    /// A diffuse-lit solid color.
    pub fn lit(r: f32, g: f32, b: f32, a: f32) -> MaterialDescription {
        MaterialDescription::Lit {
            color: vec4(r, g, b, a),
            texture: None,
            normal_map: None,
            world_tile: None,
            glow: 0.0,
        }
    }

    /// A diffuse-lit texture (white albedo tint).
    pub fn lit_texture(tex: TextureDescription) -> MaterialDescription {
        MaterialDescription::Lit {
            color: vec4(1.0, 1.0, 1.0, 1.0),
            texture: Some(tex),
            normal_map: None,
            world_tile: None,
            glow: 0.0,
        }
    }

    /// A diffuse-lit texture box-mapped by world position, repeating every
    /// `tile` metres (white albedo tint).
    pub fn lit_world_texture(tex: TextureDescription, tile: f32) -> MaterialDescription {
        MaterialDescription::Lit {
            color: vec4(1.0, 1.0, 1.0, 1.0),
            texture: Some(tex),
            normal_map: None,
            world_tile: Some(tile),
            glow: 0.0,
        }
    }

    /// A diffuse-lit surface with a tangent-space normal map perturbing the
    /// lighting. `color` is the albedo tint (no albedo texture); `normal_map` is
    /// the normal-map texture.
    pub fn lit_normal_mapped(
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        normal_map: TextureDescription,
    ) -> MaterialDescription {
        MaterialDescription::Lit {
            color: vec4(r, g, b, a),
            texture: None,
            normal_map: Some(normal_map),
            world_tile: None,
            glow: 0.0,
        }
    }
}

impl MaterialDescription {
    pub fn get(&self, context: &RenderContext, scene_context: &SceneContext) -> Box<dyn Material> {
        match self {
            MaterialDescription::Color(c) => {
                // TODO: Load from cache of assets
                let mut color_material = ColorMaterial::create(*c);
                color_material.initialize(&context);
                color_material
            }
            MaterialDescription::Texture(t) => {
                bind_texture_description(
                    t,
                    0,
                    SpriteSampling::Linear,
                    true,
                    &scene_context.texture_pipeline,
                    context,
                    scene_context,
                );

                let mut basic_material = BasicMaterial::create();
                basic_material.initialize(&context);
                basic_material
            }
            MaterialDescription::Emissive { color, texture } => {
                let use_texture = bind_optional_texture(
                    texture,
                    0,
                    &scene_context.texture_pipeline,
                    context,
                    scene_context,
                );
                let mip_bias = if self.samples_render_target() {
                    crate::render_target::MIP_BIAS
                } else {
                    0.0
                };
                let mut emissive_material =
                    EmissiveMaterial::create(*color, use_texture, mip_bias);
                emissive_material.initialize(&context);
                emissive_material
            }
            MaterialDescription::Lit {
                color,
                texture,
                normal_map,
                world_tile,
                glow,
            } => {
                // Albedo on unit 0, the normal map on unit 2 (the shadow map
                // uses unit 1). Albedo decodes through the color (sRGB)
                // pipeline; the normal map through the LINEAR one — its
                // texels are vectors, and an sRGB decode would bend them.
                let use_texture = bind_optional_texture(
                    texture,
                    0,
                    &scene_context.texture_pipeline,
                    context,
                    scene_context,
                );
                let use_normal_map = bind_optional_texture(
                    normal_map,
                    2,
                    &scene_context.linear_texture_pipeline,
                    context,
                    scene_context,
                );
                let mut lit_material = LitMaterial::create(
                    *color,
                    use_texture,
                    use_normal_map,
                    world_tile.unwrap_or(0.0),
                    *glow,
                );
                lit_material.initialize(&context);
                lit_material
            }
            MaterialDescription::SpriteTexture {
                color,
                texture,
                source_pixels,
                sampling,
            } => {
                bind_texture_description(
                    texture,
                    0,
                    *sampling,
                    false,
                    &scene_context.texture_pipeline,
                    context,
                    scene_context,
                );
                let mut material =
                    EmissiveMaterial::create_sprite(*color, source_pixels.map(Vector4::from));
                material.initialize(&context);
                material
            }
            // The blend pass sets the blend equation; the shader only
            // supplies the factor (multiply) or the term (additive).
            MaterialDescription::Multiply { color, texture }
            | MaterialDescription::Additive {
                color,
                fresnel: None,
                texture,
            } => {
                let use_texture = bind_optional_texture(
                    texture,
                    0,
                    &scene_context.texture_pipeline,
                    context,
                    scene_context,
                );
                let mut material = EmissiveMaterial::create(*color, use_texture, 0.0);
                material.initialize(&context);
                material
            }
            MaterialDescription::Additive {
                color,
                fresnel: Some(base),
                ..
            } => {
                let mut material = ReflectionMaterial::create(*color, *base);
                material.initialize(&context);
                material
            }
        }
    }
}

/// Bind an optional texture to unit `unit`; returns whether one was bound (the
/// shaders sample the texture only when their corresponding `use…` uniform is
/// set). `pipeline` picks the decode: the color (sRGB) pipeline for albedo,
/// the linear one for data maps.
fn bind_optional_texture(
    texture: &Option<TextureDescription>,
    unit: u32,
    pipeline: &std::sync::Arc<crate::asset::BuiltAssetPipeline<crate::texture::Texture2D>>,
    context: &RenderContext,
    scene_context: &SceneContext,
) -> bool {
    match texture {
        Some(t) => {
            bind_texture_description(
                t,
                unit,
                SpriteSampling::Linear,
                true,
                pipeline,
                context,
                scene_context,
            );
            true
        }
        None => false,
    }
}

/// Bind a texture description to unit `unit`: a file texture through `pipeline`
/// (the color/sRGB pipeline for albedo, the linear one for data maps such as
/// normal maps), or a render target's read texture (last completed write). A
/// target id no frame declares binds a 1x1 magenta fallback and warns once.
/// `mips`: a file texture minifies through its mip chain. Sprites pass false
/// (a sheet's frames don't align with mip blocks, so coarse mips blend
/// neighbouring frames), and so do lightmaps (their sampler has no mips).
pub(super) fn bind_texture_description(
    texture: &TextureDescription,
    unit: u32,
    sampling: SpriteSampling,
    mips: bool,
    pipeline: &std::sync::Arc<crate::asset::BuiltAssetPipeline<crate::texture::Texture2D>>,
    context: &RenderContext,
    scene_context: &SceneContext,
) {
    match texture {
        TextureDescription::File(file) => {
            let texture = context
                .asset_cache
                .load_asset_with_pipeline(pipeline.clone(), file)
                .get();
            texture.bind(unit, context);
            set_bound_texture_wrap(unit, true, context);
            set_bound_texture_filter(unit, sampling, mips && texture.mipmapped(), context);
        }
        TextureDescription::FileClamped(file) => {
            let texture = context
                .asset_cache
                .load_asset_with_pipeline(pipeline.clone(), file)
                .get();
            texture.bind(unit, context);
            set_bound_texture_wrap(unit, false, context);
            set_bound_texture_filter(unit, sampling, mips && texture.mipmapped(), context);
        }
        // `Asset.whilePending`: the first loaded chain entry binds while the
        // primary streams in (instead of the checkerboard fallback); a FAILED
        // primary keeps the fallback — failure is not pending.
        TextureDescription::FileWhilePending {
            file,
            while_pending,
        } => {
            let asset = context
                .asset_cache
                .load_asset_with_pipeline(pipeline.clone(), file);
            let texture = crate::asset::resolve_while_pending(
                &context.asset_cache,
                pipeline,
                &asset,
                while_pending,
            );
            texture.bind(unit, context);
            set_bound_texture_wrap(unit, true, context);
            set_bound_texture_filter(unit, sampling, mips && texture.mipmapped(), context);
        }
        TextureDescription::FileClampedWhilePending {
            file,
            while_pending,
        } => {
            let asset = context
                .asset_cache
                .load_asset_with_pipeline(pipeline.clone(), file);
            let texture = crate::asset::resolve_while_pending(
                &context.asset_cache,
                pipeline,
                &asset,
                while_pending,
            );
            texture.bind(unit, context);
            set_bound_texture_wrap(unit, false, context);
            set_bound_texture_filter(unit, sampling, mips && texture.mipmapped(), context);
        }
        TextureDescription::Builtin(which) => {
            // Select the unit BEFORE the lazy upload, for the same reason the
            // render-target fallback does: creating the texture binds/unbinds
            // TEXTURE_2D on the active unit.
            unsafe {
                context.gl.active_texture(glow::TEXTURE0 + unit);
            }
            let texture = scene_context.builtin_texture(context.gl, *which);
            unsafe {
                context.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            }
            set_bound_texture_wrap(unit, false, context);
            set_bound_texture_filter(unit, sampling, false, context);
        }
        // Its own GL object, with wrap and filter set at upload.
        TextureDescription::Data(pixels) => unsafe {
            // Select the unit BEFORE the lazy upload (it binds TEXTURE_2D).
            context.gl.active_texture(glow::TEXTURE0 + unit);
            let texture = scene_context.pixel_texture(context.gl, pixels);
            context.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        },
        TextureDescription::Layered { base, intensities } => unsafe {
            context.gl.active_texture(glow::TEXTURE0 + unit);
            let texture = scene_context.layered_texture(context.gl, base, intensities);
            context.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        },
        TextureDescription::RenderTarget(id) => {
            // Select the unit BEFORE any lazy fallback creation: creating the
            // fallback binds/unbinds TEXTURE_2D on the active unit, which would
            // otherwise clobber a texture bound to a lower unit moments ago
            // (e.g. a Lit albedo on unit 0 while resolving a missing normal
            // map on unit 2).
            unsafe {
                context.gl.active_texture(glow::TEXTURE0 + unit);
            }
            let texture = scene_context
                .render_target_read_texture(id)
                .unwrap_or_else(|| {
                    scene_context.warn_once(
                        id,
                        &format!(
                            "[render-target] a material samples \"{id}\" but no \
Frame.withRenderTarget declares it — binding the magenta fallback"
                        ),
                    );
                    scene_context.fallback_texture(context.gl)
                });
            unsafe {
                context.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            }
        }
    }
}

/// File textures share cached GL objects, so every bind reasserts the caller's
/// wrapping mode rather than leaking a prior model/sprite use of that texture.
fn set_bound_texture_wrap(unit: u32, repeat: bool, context: &RenderContext) {
    let wrap = if repeat {
        glow::REPEAT
    } else {
        glow::CLAMP_TO_EDGE
    };
    unsafe {
        context.gl.active_texture(glow::TEXTURE0 + unit);
        context
            .gl
            .tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap as i32);
        context
            .gl
            .tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, wrap as i32);
    }
}

/// File textures share cached GL objects, so every material bind establishes
/// its own filter rather than inheriting the previous sprite/model draw. A
/// `mipmapped` texture minifies through its mips.
fn set_bound_texture_filter(
    unit: u32,
    sampling: SpriteSampling,
    mipmapped: bool,
    context: &RenderContext,
) {
    let linear = matches!(sampling, SpriteSampling::Linear);
    let filter = if linear { glow::LINEAR } else { glow::NEAREST };
    let min_filter = crate::texture::min_filter(linear, mipmapped);
    unsafe {
        context.gl.active_texture(glow::TEXTURE0 + unit);
        context
            .gl
            .tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, min_filter as i32);
        context
            .gl
            .tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter as i32);
    }
}

fn serialize_vec4<S>(v: &Vector4<f32>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let array: [f32; 4] = [v.x, v.y, v.z, v.w];
    array.serialize(serializer)
}

fn deserialize_vec4<'de, D>(deserializer: D) -> Result<Vector4<f32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let array = <[f32; 4]>::deserialize(deserializer)?;
    Ok(Vector4::new(array[0], array[1], array[2], array[3]))
}

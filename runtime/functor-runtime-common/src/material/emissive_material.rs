use cgmath::Matrix4;
use cgmath::Vector4;

use crate::fog::{FogUniforms, FOG_GLSL};
use crate::shader_program::ShaderProgram;
use crate::shader_program::UniformLocation;
use crate::{PerView, RenderContext};

use super::Material;

// Self-lit ("emissive") surface: emits a constant color, optionally modulated
// by a texture (neon signage). Rendered fullbright — no lighting term — so once
// real lights land this stays bright while lit surfaces are shaded around it.
const VERTEX_SHADER_SOURCE: &str = r#"
        layout (location = 0) in vec3 inPos;
        layout (location = 1) in vec2 inTex;

        uniform mat4 world;
        uniform mat4 view;
        uniform mat4 projection;

        out highp vec2 texCoord;
        out vec3 worldPos;

        void main() {
            texCoord = inTex;
            worldPos = (world * vec4(inPos, 1.0)).xyz;
            gl_Position = projection * view * world * vec4(inPos, 1.0);
        }
"#;

// Fog still applies to emissive surfaces — fog occludes glow — so a distant
// neon sign fades into the murk like everything else.
const FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in highp vec2 texCoord;
        in highp vec3 worldPos; // full precision for the fog distance (see FOG_GLSL)

        uniform vec4 emissiveColor;
        uniform sampler2D texture1;
        uniform int useTexture;
        uniform float mipBias;
        // Top-left-origin source pixels: x, y, width, height. Sampling from
        // texel centers keeps atlas neighbors out at both linear and nearest
        // filtering.
        uniform highp vec4 sourcePixels;
        uniform int useSourcePixels;

        void main() {
            vec4 c;
            if (useTexture == 1) {
                vec2 uv = texCoord;
                if (useSourcePixels == 1) {
                    highp vec2 texturePixels = vec2(textureSize(texture1, 0));
                    highp vec2 sourceMin = sourcePixels.xy + vec2(0.5);
                    highp vec2 sourceMax =
                        sourcePixels.xy + sourcePixels.zw - vec2(0.5);
                    highp vec2 samplePixel = clamp(
                        sourcePixels.xy + texCoord * sourcePixels.zw,
                        sourceMin,
                        sourceMax
                    );
                    uv = samplePixel / texturePixels;
                }
                c = texture(texture1, uv, mipBias) * emissiveColor;
            } else {
                c = emissiveColor;
            }
            fragColor = functorOutput(vec4(applyFog(c.rgb, worldPos), c.a));
        }
"#;

struct Uniforms {
    world_loc: UniformLocation,
    view_loc: UniformLocation,
    projection_loc: UniformLocation,
    emissive_color_loc: UniformLocation,
    texture_loc: UniformLocation,
    use_texture_loc: UniformLocation,
    mip_bias_loc: UniformLocation,
    source_pixels_loc: UniformLocation,
    use_source_pixels_loc: UniformLocation,
    fog: FogUniforms,
    output: crate::color_space::OutputEncodeUniform,
    pass: crate::PassUniforms,
}

static mut SHADER_PROGRAM: PerView<(ShaderProgram, Uniforms)> = PerView::new();

pub struct EmissiveMaterial {
    color: Vector4<f32>,
    use_texture: bool,
    mip_bias: f32,
    source_pixels: Option<Vector4<f32>>,
}

use crate::shader::Shader;
use crate::shader::ShaderType;

impl Material for EmissiveMaterial {
    fn initialize(&mut self, ctx: &RenderContext) {
        unsafe {
            #[allow(static_mut_refs)]
            if SHADER_PROGRAM.get(ctx).is_none() {
                let vertex_shader = Shader::build(
                    ctx.gl,
                    ShaderType::Vertex,
                    VERTEX_SHADER_SOURCE,
                    ctx.shader_version,
                );

                let fragment_source = format!("{}\n{}", FOG_GLSL, FRAGMENT_SHADER_SOURCE);
                let fragment_shader = Shader::build(
                    ctx.gl,
                    ShaderType::Fragment,
                    &fragment_source,
                    ctx.shader_version,
                );

                let shader = crate::shader_program::ShaderProgram::link(
                    &ctx.gl,
                    &vertex_shader,
                    &fragment_shader,
                );

                let uniforms = Uniforms {
                    world_loc: shader.get_uniform_location(ctx.gl, "world"),
                    view_loc: shader.get_uniform_location(ctx.gl, "view"),
                    projection_loc: shader.get_uniform_location(ctx.gl, "projection"),
                    emissive_color_loc: shader.get_uniform_location(ctx.gl, "emissiveColor"),
                    texture_loc: shader.get_uniform_location(ctx.gl, "texture1"),
                    use_texture_loc: shader.get_uniform_location(ctx.gl, "useTexture"),
                    mip_bias_loc: shader.get_uniform_location(ctx.gl, "mipBias"),
                    source_pixels_loc: shader.get_uniform_location(ctx.gl, "sourcePixels"),
                    use_source_pixels_loc: shader.get_uniform_location(ctx.gl, "useSourcePixels"),
                    fog: FogUniforms::get(&shader, ctx.gl),
                    output: crate::color_space::OutputEncodeUniform::get(&shader, ctx.gl),
                    pass: Default::default(),
                };

                SHADER_PROGRAM.set(ctx, (shader, uniforms));
            }
        }
    }

    fn draw_opaque(
        &self,
        ctx: &RenderContext,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        world_matrix: &Matrix4<f32>,
        _skinning_data: &[Matrix4<f32>],
    ) -> bool {
        unsafe {
            #[allow(static_mut_refs)]
            if let Some((shader, uniforms)) = SHADER_PROGRAM.get(ctx) {
                let p = shader;
                p.use_program(ctx.gl);

                p.set_uniform_matrix4(ctx.gl, &uniforms.world_loc, world_matrix);
                if uniforms.pass.begin(ctx) {
                    p.set_uniform_matrix4(ctx.gl, &uniforms.view_loc, view_matrix);
                    p.set_uniform_matrix4(ctx.gl, &uniforms.projection_loc, projection_matrix);
                    p.set_uniform_1i(ctx.gl, &uniforms.texture_loc, 0);
                    uniforms.fog.set(p, ctx.gl, ctx.fog, ctx.sky_gradient, &ctx.camera_pos);
                }
                // Authored color: decode sRGB→linear at the uniform boundary.
                p.set_uniform_vec4(
                    ctx.gl,
                    &uniforms.emissive_color_loc,
                    &crate::color_space::srgb_to_linear_vec4(self.color),
                );
                p.set_uniform_1i(ctx.gl, &uniforms.use_texture_loc, self.use_texture as i32);
                p.set_uniform_1f(ctx.gl, &uniforms.mip_bias_loc, self.mip_bias);
                p.set_uniform_vec4(
                    ctx.gl,
                    &uniforms.source_pixels_loc,
                    &self
                        .source_pixels
                        .unwrap_or_else(|| Vector4::new(0.0, 0.0, 0.0, 0.0)),
                );
                p.set_uniform_1i(
                    ctx.gl,
                    &uniforms.use_source_pixels_loc,
                    self.source_pixels.is_some() as i32,
                );
                uniforms.output.set(p, ctx.gl, ctx.output_srgb_encode, ctx.output_alpha());
            }
        }

        true
    }
}

impl EmissiveMaterial {
    /// `use_texture` expects a texture already bound to unit 0 (the caller binds
    /// it); the sampled texel is multiplied by `color` as a tint. `mip_bias` is
    /// added to its mip level.
    pub fn create(color: Vector4<f32>, use_texture: bool, mip_bias: f32) -> Box<dyn Material> {
        Box::new(EmissiveMaterial {
            color,
            use_texture,
            mip_bias,
            source_pixels: None,
        })
    }

    /// A sprite texture optionally restricted to a top-left-origin source
    /// rectangle in pixels.
    pub fn create_sprite(
        color: Vector4<f32>,
        source_pixels: Option<Vector4<f32>>,
    ) -> Box<dyn Material> {
        Box::new(EmissiveMaterial {
            color,
            use_texture: true,
            mip_bias: 0.0,
            source_pixels,
        })
    }
}

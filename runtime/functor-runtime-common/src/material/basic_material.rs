use cgmath::Matrix4;

use crate::fog::{FogUniforms, FOG_GLSL};
use crate::shader_program::ShaderProgram;
use crate::shader_program::UniformLocation;
use crate::{PerView, RenderContext};

use super::Material;

const VERTEX_SHADER_SOURCE: &str = r#"
        layout (location = 0) in vec3 inPos;
        layout (location = 1) in vec2 inTex;
        layout (location = 6) in vec4 inColor; // white unless a model's mesh has colours

        uniform mat4 world;
        uniform mat4 view;
        uniform mat4 projection;

        out vec2 texCoord;
        out vec3 worldPos;
        out vec4 vertexColor;

        void main() {
            vertexColor = inColor;
            texCoord = inTex;
            worldPos = (world * vec4(inPos, 1.0)).xyz;
            gl_Position = projection * view * world * vec4(inPos, 1.0);
        }
"#;

const FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in vec2 texCoord;
        in highp vec3 worldPos; // full precision for the fog distance (see FOG_GLSL)
        in vec4 vertexColor;

        uniform sampler2D texture1;

        void main() {
            vec4 c = texture(texture1, texCoord) * vertexColor;
            fragColor = functorOutput(vec4(applyFog(c.rgb, worldPos), c.a));
        }
"#;

struct Uniforms {
    world_loc: UniformLocation,
    view_loc: UniformLocation,
    projection_loc: UniformLocation,
    texture_loc: UniformLocation,
    fog: FogUniforms,
    output: crate::color_space::OutputEncodeUniform,
    pass: crate::PassUniforms,
}

// TODO: We'll have to re-think this pattern
// Maybe we need a shader repository or something to pull from
static mut SHADER_PROGRAM: PerView<(ShaderProgram, Uniforms)> = PerView::new();

pub struct BasicMaterial;

use crate::shader::Shader;
use crate::shader::ShaderType;

impl Material for BasicMaterial {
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

                // fragment shader
                let fragment_source = format!("{}\n{}", FOG_GLSL, FRAGMENT_SHADER_SOURCE);
                let fragment_shader = Shader::build(
                    ctx.gl,
                    ShaderType::Fragment,
                    &fragment_source,
                    ctx.shader_version,
                );
                // link shaders

                let shader = crate::shader_program::ShaderProgram::link(
                    &ctx.gl,
                    &vertex_shader,
                    &fragment_shader,
                );

                let uniforms = Uniforms {
                    world_loc: shader.get_uniform_location(ctx.gl, "world"),
                    view_loc: shader.get_uniform_location(ctx.gl, "view"),
                    projection_loc: shader.get_uniform_location(ctx.gl, "projection"),
                    texture_loc: shader.get_uniform_location(ctx.gl, "texture1"),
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
            // TODO: Find another approach to do this - maybe a shader repository?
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
                uniforms.output.set(p, ctx.gl, ctx.output_srgb_encode, ctx.output_alpha());
                crate::render::pin_white_vertex_color(ctx.gl, crate::render::VERTEX_COLOR_LOCATION);
            }
        }

        true
    }
}

impl BasicMaterial {
    pub fn create() -> Box<dyn Material> {
        Box::new(BasicMaterial)
    }
}

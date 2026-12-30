use cgmath::Matrix4;

use crate::math::normal_matrix;

use crate::fog::{FogUniforms, FOG_GLSL};
use crate::light::{lighting_glsl, LightingUniforms};
use crate::shader_program::ShaderProgram;
use crate::shader_program::UniformLocation;
use crate::{PerView, RenderContext};

use super::Material;

// The skinned counterpart of `LitMaterial`: position AND normal deform by the
// same joint blend (the normal by the world normal matrix composed with
// `mat3(skinMatrix)` — the `SkinnedNormalDebugMaterial` convention), then the
// fragment shades with the
// shared lighting GLSL, so skinned glTF models are lit (and receive shadows)
// exactly like lit static geometry. Albedo is the mesh's base-color texture
// (unit 0, bound by the model draw path).
pub(super) const VERTEX_SHADER_SOURCE: &str = r#"
        #define MAX_JOINTS 200

        layout (location = 0) in vec3 inPos;
        layout (location = 1) in vec2 inTex;
        layout (location = 2) in vec3 inNormal;
        layout (location = 4) in vec4 inJointIndices;
        layout (location = 5) in vec4 inWeights;
        layout (location = 6) in vec4 inColor;

        uniform mat4 jointTransforms[MAX_JOINTS];
        uniform mat4 world;
        // transpose(inverse(mat3(world))) — see LitMaterial. The joint blend
        // keeps its plain `mat3(skinMatrix)`, which ASSUMES the blended joint
        // transform is rigid; a non-uniformly scaled joint (squash-and-stretch
        // keyframes) still shades incorrectly — unchanged, pre-existing.
        uniform mat3 normalMatrix;
        uniform mat4 view;
        uniform mat4 projection;

        out vec2 texCoord;
        out vec3 worldNormal;
        out vec3 worldPos;
        out vec4 vertexColor;

        void main() {
            vertexColor = inColor;

            // Compute the skinning matrix
            mat4 skinMatrix =
                inWeights.x * jointTransforms[int(inJointIndices.x)] +
                inWeights.y * jointTransforms[int(inJointIndices.y)] +
                inWeights.z * jointTransforms[int(inJointIndices.z)] +
                inWeights.w * jointTransforms[int(inJointIndices.w)];

            texCoord = inTex;
            worldNormal = normalMatrix * mat3(skinMatrix) * inNormal;
#ifdef UNIT_NORMALS
            worldNormal = normalize(worldNormal);
#endif

            // Apply the skinning transformation
            vec4 skinnedPos = skinMatrix * vec4(inPos, 1.0);
            worldPos = (world * skinnedPos).xyz;

            gl_Position = projection * view * world * skinnedPos;
        }
"#;

// Concatenated after `FOG_GLSL` + `lighting_glsl()` (the shared light loop /
// shadow sampling / specular uniforms) — the same shading as `LitMaterial`
// with the sampled texel as albedo.
const FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in vec2 texCoord;
        in vec3 worldNormal;
        in highp vec3 worldPos; // full precision for the light loop (see lighting_glsl)
        in vec4 vertexColor;

        uniform sampler2D texture1;
        uniform bool unlit; // fullbright: no lights, no highlight

        void main() {
            vec3 n = normalize(worldNormal);
            vec3 diffuseLight = vec3(1.0);
            vec3 specularLight = vec3(0.0);
            if (!unlit) {
                accumulateLights(n, worldPos, diffuseLight, specularLight);
            }

            vec4 albedo = texture(texture1, texCoord) * vertexColor;
            fragColor = functorOutput(
                vec4(applyFog(albedo.rgb * diffuseLight + specularLight, worldPos), albedo.a));
        }
"#;

struct Uniforms {
    world_loc: UniformLocation,
    normal_matrix_loc: UniformLocation,
    view_loc: UniformLocation,
    projection_loc: UniformLocation,
    texture_loc: UniformLocation,
    unlit_loc: UniformLocation,
    joint_transforms_loc: UniformLocation,
    lighting: LightingUniforms,
    fog: FogUniforms,
    output: crate::color_space::OutputEncodeUniform,
    pass: crate::PassUniforms,
}

// TODO: We'll have to re-think this pattern
// Maybe we need a shader repository or something to pull from
static mut SHADER_PROGRAM: PerView<(ShaderProgram, Uniforms)> = PerView::new();

/// Lit by the frame's lights, or fullbright under its fog.
pub struct SkinnedMaterial {
    unlit: bool,
}

use crate::shader::Shader;
use crate::shader::ShaderType;

impl Material for SkinnedMaterial {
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
                let fragment_source =
                    format!("{}\n{}\n{}", FOG_GLSL, lighting_glsl(), FRAGMENT_SHADER_SOURCE);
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
                    normal_matrix_loc: shader.get_uniform_location(ctx.gl, "normalMatrix"),
                    view_loc: shader.get_uniform_location(ctx.gl, "view"),
                    projection_loc: shader.get_uniform_location(ctx.gl, "projection"),
                    texture_loc: shader.get_uniform_location(ctx.gl, "texture1"),
                    unlit_loc: shader.get_uniform_location(ctx.gl, "unlit"),
                    joint_transforms_loc: shader.get_uniform_location(ctx.gl, "jointTransforms"),
                    lighting: LightingUniforms::get(&shader, ctx.gl),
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
        skinning_data: &[Matrix4<f32>],
    ) -> bool {
        unsafe {
            // TODO: Find another approach to do this - maybe a shader repository?
            #[allow(static_mut_refs)]
            if let Some((shader, uniforms)) = SHADER_PROGRAM.get(ctx) {
                let p = shader;
                p.use_program(ctx.gl);

                if uniforms.pass.begin(ctx) {
                    p.set_uniform_matrix4(ctx.gl, &uniforms.view_loc, view_matrix);
                    p.set_uniform_matrix4(ctx.gl, &uniforms.projection_loc, projection_matrix);
                    p.set_uniform_1i(ctx.gl, &uniforms.texture_loc, 0);
                    uniforms.lighting.set_pass(p, ctx, view_matrix);
                    uniforms.fog.set(p, ctx.gl, ctx.fog, ctx.sky_gradient, &ctx.camera_pos);
                }

                p.set_uniform_1i(ctx.gl, &uniforms.unlit_loc, self.unlit as i32);
                p.set_uniform_matrix4(ctx.gl, &uniforms.world_loc, world_matrix);
                p.set_uniform_matrix3(
                    ctx.gl,
                    &uniforms.normal_matrix_loc,
                    &normal_matrix(world_matrix),
                );

                let joint_matrices = crate::model::flatten_joint_matrices(skinning_data);

                p.set_uniform_matrix4fv(ctx.gl, &uniforms.joint_transforms_loc, &joint_matrices);
                LightingUniforms::bind_shadow_map(ctx);
                // Per draw: a translucent subtree switches the alpha mode.
                uniforms.output.set(p, ctx.gl, ctx.output_srgb_encode, ctx.output_alpha());
            }
        }

        true
    }
}

impl SkinnedMaterial {
    pub const UNLIT: SkinnedMaterial = SkinnedMaterial { unlit: true };

    pub fn create() -> Box<dyn Material> {
        Box::new(SkinnedMaterial { unlit: false })
    }
}

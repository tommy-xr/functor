use glow::*;

pub struct Shader {
    pub shader_id: glow::Shader,
}

pub enum ShaderType {
    Fragment,
    Vertex,
}

impl Shader {
    pub fn build(
        gl: &glow::Context,
        shader_type: ShaderType,
        shader_contents: &str,
        opengl_version: &str,
    ) -> Shader {
        let shader_source = convert(shader_contents, opengl_version, &shader_type);
        Shader::compile(gl, shader_type, &shader_source)
    }

    fn compile(gl: &glow::Context, shader_type: ShaderType, shader_source: &str) -> Shader {
        let (gl_shader_type, gl_shader_description) = match &shader_type {
            ShaderType::Fragment => (glow::FRAGMENT_SHADER, "FRAGMENT"),
            ShaderType::Vertex => (glow::VERTEX_SHADER, "VERTEX"),
        };

        let shader;
        unsafe {
            shader = gl
                .create_shader(gl_shader_type)
                .expect("Cannot create shader");
            gl.shader_source(shader, shader_source);
            gl.compile_shader(shader);

            if !gl.get_shader_compile_status(shader) {
                panic!(
                    "{}:{}",
                    gl_shader_description,
                    gl.get_shader_info_log(shader)
                );
            }
        }

        Shader { shader_id: shader }
    }
}

/**
 * convert converts an agnostic shader to either 320 es or 410
 *
 * Every shader gets `functorSrgbToLinear`
 * ([`crate::color_space::SRGB_DECODE_GLSL`]) for decoding sRGB-authored
 * inputs; fragment shaders also get `functorOutput`
 * ([`crate::color_space::OUTPUT_ENCODE_GLSL`]), the linear→sRGB output
 * epilogue gated by `uOutputFlags` (sRGB encode, alpha mode). Shaders that never reference them
 * (depth) have them optimized out.
 *
 * `functorEye(position)` is the eye being drawn, given the one the pass's
 * uniforms name. Built with [`crate::multiview::SHADER_VERSION`], a shader draws
 * both eyes at once ([`both_eyes`]). `functorView` is 0, or 1 while drawing the
 * right eye there.
 */
fn convert(shader: &str, shader_version: &str, shader_type: &ShaderType) -> String {
    // Compatibility context for shader
    let preamble: &str = r#"
            #ifndef GL_ES
            #define highp
            #else
            precision mediump float;
            #endif
    "#;

    let output_encode = match shader_type {
        ShaderType::Fragment => crate::color_space::OUTPUT_ENCODE_GLSL,
        ShaderType::Vertex => "",
    };

    let (before, after) = if shader_version == crate::multiview::SHADER_VERSION {
        both_eyes(shader_type)
    } else {
        ("#define functorEye(eye) (eye)\n#define functorView 0".to_string(), "")
    };

    [
        shader_version,
        "\n",
        preamble,
        crate::color_space::SRGB_DECODE_GLSL,
        output_encode,
        &before,
        shader,
        after,
    ]
    .join("\n")
}

/// What a shader of a program drawing both eyes at once adds, before and after
/// its own source. A vertex shader runs once per eye: its `main` places the
/// vertex for the left, and the added one moves it over for the right. A shader
/// that places each eye's vertices itself defines `functorPlacesBothEyes`.
fn both_eyes(shader_type: &ShaderType) -> (String, &'static str) {
    // `multiview::OtherEye::block`. Precision must match across the stages.
    let block = r#"
            layout(std140) uniform FunctorOtherEye {
                highp mat4 functorOtherEyeClip;
                highp vec4 functorOtherEyeOffset;
            };
            #define functorEye(eye) (gl_ViewID_OVR == 1u ? (eye) + functorOtherEyeOffset.xyz : (eye))
            #define functorView int(gl_ViewID_OVR)
    "#;
    match shader_type {
        ShaderType::Fragment => (block.to_string(), ""),
        ShaderType::Vertex => (
            format!("layout(num_views = 2) in;\n{block}\n#define main functorLeftEyeMain\n"),
            r#"
            #undef main
            void main() {
                functorLeftEyeMain();
                #ifndef functorPlacesBothEyes
                if (gl_ViewID_OVR == 1u) {
                    gl_Position = functorOtherEyeClip * gl_Position;
                }
                #endif
            }
    "#,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiview::SHADER_VERSION;

    #[test]
    fn a_two_view_vertex_shader_wraps_main_and_requires_the_extension_first() {
        let source = convert("void main() { gl_Position = vec4(0.0); }", SHADER_VERSION, &ShaderType::Vertex);
        assert!(source.starts_with("#version 300 es\n#extension GL_OVR_multiview2 : require\n"));
        let at = |text: &str| source.find(text).unwrap_or_else(|| panic!("no {text}"));
        assert!(at("num_views = 2") < at("#define main") && at("#define main") < at("vec4(0.0)"));
        assert!(at("vec4(0.0)") < at("#undef main") && at("#undef main") < at("functorOtherEyeClip *"));
    }

    #[test]
    fn a_two_view_fragment_shader_shades_from_its_own_eye() {
        let two = convert("", SHADER_VERSION, &ShaderType::Fragment);
        assert!(two.contains("functorOtherEyeOffset.xyz") && !two.contains("num_views"));
        let one = convert("", "#version 300 es", &ShaderType::Fragment);
        assert!(one.contains("#define functorView 0"));
        assert!(one.contains("#define functorEye(eye) (eye)") && !one.contains("gl_ViewID_OVR"));
    }
}

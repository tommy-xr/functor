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

    /// [`Shader::build`] for a vertex shader drawing both eyes at once
    /// ([`crate::multiview`]). ES 3 only; its program must set
    /// `functorOtherEye`.
    pub fn build_multiview_vertex(
        gl: &glow::Context,
        shader_contents: &str,
        opengl_version: &str,
    ) -> Shader {
        let source = both_eyes(shader_contents, opengl_version);
        Shader::compile(gl, ShaderType::Vertex, &source)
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

    [
        shader_version,
        "\n",
        preamble,
        crate::color_space::SRGB_DECODE_GLSL,
        output_encode,
        shader,
    ]
    .join("\n")
}

/// A vertex shader run once per eye: its `main` places the vertex for the left
/// eye, and the added one moves it over for the right.
fn both_eyes(shader: &str, shader_version: &str) -> String {
    // `#extension` has to come before any other code.
    let header = format!("{shader_version}\n#extension GL_OVR_multiview2 : require");
    let body = format!(
        r#"
        layout(num_views = 2) in;
        #define main functorLeftEyeMain
        {shader}
        #undef main
        uniform highp mat4 functorOtherEye;
        void main() {{
            functorLeftEyeMain();
            if (gl_ViewID_OVR == 1u) {{
                gl_Position = functorOtherEye * gl_Position;
            }}
        }}
    "#
    );
    convert(&body, &header, &ShaderType::Vertex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_eyes_wraps_main_and_requires_the_extension_first() {
        let source = both_eyes("void main() { gl_Position = vec4(0.0); }", "#version 300 es");
        assert!(source.starts_with("#version 300 es\n#extension GL_OVR_multiview2 : require\n"));
        let at = |text: &str| source.find(text).unwrap_or_else(|| panic!("no {text}"));
        assert!(at("num_views = 2") < at("#define main") && at("#define main") < at("vec4(0.0)"));
        assert!(at("vec4(0.0)") < at("#undef main") && at("#undef main") < at("gl_ViewID_OVR"));
    }
}

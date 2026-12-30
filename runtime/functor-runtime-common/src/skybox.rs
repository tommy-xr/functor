use serde::{Deserialize, Serialize};

/// The six faces of a cubemap skybox, by asset path (+X, -X, +Y, -Y, +Z, -Z —
/// the GL `TEXTURE_CUBE_MAP_POSITIVE_X + i` upload order). Frame-level: drawn
/// behind everything right after the pass's clear, so render-target inner
/// frames can carry their own sky. While the faces load, the pass's clear
/// color shows; a face that fails to load disables the skybox with one
/// warning. Fog does NOT apply to the skybox — it IS the horizon.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyboxDescription {
    pub px: String,
    pub nx: String,
    pub py: String,
    pub ny: String,
    pub pz: String,
    pub nz: String,
}

impl SkyboxDescription {
    pub fn new(
        px: impl Into<String>,
        nx: impl Into<String>,
        py: impl Into<String>,
        ny: impl Into<String>,
        pz: impl Into<String>,
        nz: impl Into<String>,
    ) -> SkyboxDescription {
        SkyboxDescription {
            px: px.into(),
            nx: nx.into(),
            py: py.into(),
            ny: ny.into(),
            pz: pz.into(),
            nz: nz.into(),
        }
    }

    /// The faces in GL upload order (`TEXTURE_CUBE_MAP_POSITIVE_X + i`).
    pub fn faces(&self) -> [&str; 6] {
        [&self.px, &self.nx, &self.py, &self.ny, &self.pz, &self.nz]
    }
}

// The skybox draw's shaders (used by `SceneContext::draw_skybox`). The unit
// cube's positions double as the cubemap sample direction; the views come
// without their translation, so the box is glued to each eye.
pub const SKYBOX_VERTEX_SHADER_SOURCE: &str = r#"
        #define functorPlacesBothEyes
        layout (location = 0) in vec3 inPos;

        // `multiview::about_each_eye`.
        uniform mat4 viewProjection[2];

        out vec3 texDir;

        void main() {
            texDir = inPos;
            vec4 pos = viewProjection[functorView] * vec4(inPos, 1.0);
            // z = w -> NDC depth exactly 1.0: never near/far-clipped regardless
            // of the camera's near plane (the cube's size is irrelevant), and
            // it passes the LEQUAL depth test against the cleared 1.0.
            gl_Position = pos.xyww;
        }
"#;

pub const SKYBOX_FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in vec3 texDir;

        uniform samplerCube skybox;

        void main() {
            fragColor = functorOutput(texture(skybox, texDir));
        }
"#;

/// `Frame.withSkyGradient`'s fullscreen triangle at the far depth (no vertex
/// buffer). `farPoint` unprojects each corner through the translation-free
/// view, so it is the eye-relative far-plane point: the view ray under a
/// perspective camera, and what the fog measures under an orthographic one.
pub const SKY_GRADIENT_VERTEX_SHADER_SOURCE: &str = r#"
        #define functorPlacesBothEyes
        // Of `multiview::about_each_eye`.
        uniform highp mat4 inverseViewProjection[2];

        out highp vec4 farPoint;

        void main() {
            vec2 pos = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2)) * 2.0 - 1.0;
            farPoint = inverseViewProjection[functorView] * vec4(pos, 1.0, 1.0);
            gl_Position = vec4(pos, 1.0, 1.0);
        }
"#;

/// `Frame.withSkyGradient`'s fragment shader, after `FOG_GLSL` (for
/// `skyGradient`, the function the fog shares).
pub const SKY_GRADIENT_FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in highp vec4 farPoint;

        uniform vec3 skyHorizon;
        uniform vec3 skyZenith;

        void main() {
            fragColor = functorOutput(
                vec4(skyGradient(skyHorizon, skyZenith, farPoint.xyz / farPoint.w), 1.0));
        }
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_are_in_gl_upload_order() {
        let sky = SkyboxDescription::new("px", "nx", "py", "ny", "pz", "nz");
        assert_eq!(sky.faces(), ["px", "nx", "py", "ny", "pz", "nz"]);
    }
}

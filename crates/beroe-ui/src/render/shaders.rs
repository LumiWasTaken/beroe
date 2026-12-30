//! GLSL ES 1.00 shaders with desktop GLSL 1.20 / 1.50 header adaptation.

use crate::render::gl_api::{
    GLint, GLuint, GlApi, GlError, GlFlavor, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlslTarget {
    Gles100,
    Desktop120,
    Desktop150Core,
}

// Unextended GLES 2.0 guarantees only 8 vertex attributes and 8 vec4 varyings.
pub const SDF_RECT_VERT_GLSL_100: &str = r#"#version 100
precision highp float;

uniform vec2 u_canvas_size;

attribute vec4 a_rect;
attribute vec4 a_geom;
attribute vec4 a_effects;
attribute vec4 a_color_start;
attribute vec4 a_color_end;
attribute vec4 a_border_color;
attribute vec2 a_grad_dir;
attribute vec4 a_glow_color;

varying mediump vec4 v_local_half;
varying mediump vec4 v_radii_fx;
varying mediump vec4 v_shadow_grad;
varying lowp vec4 v_color_start;
varying lowp vec4 v_color_end;
varying lowp vec4 v_border_color;
varying lowp vec4 v_glow_color;

void main() {
    vec2 ndc = vec2(
        (a_rect.x / u_canvas_size.x) * 2.0 - 1.0,
        1.0 - (a_rect.y / u_canvas_size.y) * 2.0
    );
    gl_Position = vec4(ndc, 0.0, 1.0);

    v_local_half = vec4(a_rect.zw, a_geom.xy);
    v_radii_fx = vec4(a_geom.zw, a_effects.xy);
    v_shadow_grad = vec4(a_effects.zw, a_grad_dir);
    v_color_start = a_color_start;
    v_color_end = a_color_end;
    v_border_color = a_border_color;
    v_glow_color = a_glow_color;
}
"#;

pub const SDF_RECT_FRAG_GLSL_100: &str = r#"#version 100
precision mediump float;

varying mediump vec4 v_local_half;
varying mediump vec4 v_radii_fx;
varying mediump vec4 v_shadow_grad;
varying lowp vec4 v_color_start;
varying lowp vec4 v_color_end;
varying lowp vec4 v_border_color;
varying lowp vec4 v_glow_color;

float sd_round_box(vec2 p, vec2 half_size, float radius) {
    vec2 q = abs(p) - half_size + vec2(radius);
    float outside = (q.x > 0.0 && q.y > 0.0) ? length(q) : max(q.x, q.y);
    return outside - radius;
}

vec4 blend_over_pm(vec4 src_straight, vec4 dst_pm) {
    vec4 src_pm = vec4(src_straight.rgb * src_straight.a, src_straight.a);
    return src_pm + dst_pm * (1.0 - src_pm.a);
}

void main() {
    vec2 p = v_local_half.xy;
    vec2 half_size = v_local_half.zw;
    float radius = clamp(v_radii_fx.x, 0.0, min(half_size.x, half_size.y));
    float border_w = v_radii_fx.y;
    float glow_r = v_radii_fx.z;
    float shadow_blur = v_radii_fx.w;
    float shadow_offset_y = v_shadow_grad.x;
    float shadow_alpha = v_shadow_grad.y;
    vec2 grad_dir = v_shadow_grad.zw;

    // Fast path for plain solid/gradient quads with no shadow, border, or outer glow.
    if (shadow_alpha <= 0.001 && glow_r <= 0.01 && border_w <= 0.01) {
        lowp vec4 base_col = v_color_start;
        float g_manhattan = abs(grad_dir.x) + abs(grad_dir.y);
        if (g_manhattan > 0.001) {
            vec2 norm_p = p / max(half_size, vec2(0.5));
            float t = clamp(dot(norm_p, grad_dir) * 0.5 + 0.5, 0.0, 1.0);
            base_col = mix(v_color_start, v_color_end, t);
        }
        if (radius > 0.05) {
            float d_fast = sd_round_box(p, half_size, radius);
            base_col.a *= clamp(0.5 - d_fast * 0.77, 0.0, 1.0);
        }
        gl_FragColor = vec4(base_col.rgb * base_col.a, base_col.a);
        return;
    }

    float d = sd_round_box(p, half_size, radius);
    lowp float max_fill_a = max(v_color_start.a, v_color_end.a);
    if (d < -0.65 && shadow_alpha <= 0.001 && max_fill_a <= 0.001) {
        gl_FragColor = vec4(0.0);
        return;
    }

    vec4 accum_pm = vec4(0.0);

    if (shadow_alpha > 0.001) {
        float ds = sd_round_box(p - vec2(0.0, shadow_offset_y), half_size, radius);
        float blur = max(shadow_blur, 0.75);
        float s_mask = (1.0 - smoothstep(-blur * 0.35, blur, ds)) * shadow_alpha;
        accum_pm = blend_over_pm(vec4(0.0, 0.0, 0.0, s_mask), accum_pm);
    }

    if (glow_r > 0.01 && v_glow_color.a > 0.001 && d > -0.65) {
        float glow_d = max(d - max(border_w, 0.0), 0.0);
        float gt = clamp(1.0 - glow_d / glow_r, 0.0, 1.0);
        float inner_clip = smoothstep(-0.65, 0.0, d);
        float glow_a = gt * gt * inner_clip * v_glow_color.a * 0.42;
        accum_pm = blend_over_pm(vec4(v_glow_color.rgb, glow_a), accum_pm);
    }

    if (max_fill_a > 0.001 && d < 0.65) {
        float fill_cov = clamp(0.5 - d * 0.77, 0.0, 1.0);
        float t = 0.0;
        if (abs(grad_dir.x) + abs(grad_dir.y) > 0.001) {
            vec2 norm_p = p / max(half_size, vec2(0.5));
            t = clamp(dot(norm_p, grad_dir) * 0.5 + 0.5, 0.0, 1.0);
        }
        lowp vec4 fill_col = mix(v_color_start, v_color_end, t);
        fill_col.a *= fill_cov;
        accum_pm = blend_over_pm(fill_col, accum_pm);
    }

    if (border_w > 0.01 && v_border_color.a > 0.001) {
        float outer_edge = 1.0 - smoothstep(border_w - 0.65, border_w + 0.65, d);
        float inner_edge = smoothstep(-0.65, 0.65, d);
        float ring_cov = outer_edge * inner_edge;
        vec4 stroke = vec4(v_border_color.rgb, v_border_color.a * ring_cov);
        accum_pm = blend_over_pm(stroke, accum_pm);
    }

    gl_FragColor = accum_pm;
}
"#;

pub const TEXTURED_QUAD_VERT_GLSL_100: &str = r#"#version 100
precision highp float;

uniform vec2 u_canvas_size;

attribute vec4 a_pos_uv;
attribute vec4 a_color;
attribute vec4 a_local_half;
attribute vec2 a_params;

varying highp vec2 v_uv;
varying lowp vec4 v_color;
varying mediump vec4 v_local_half;
varying mediump vec2 v_params;

void main() {
    vec2 ndc = vec2(
        (a_pos_uv.x / u_canvas_size.x) * 2.0 - 1.0,
        1.0 - (a_pos_uv.y / u_canvas_size.y) * 2.0
    );
    gl_Position = vec4(ndc, 0.0, 1.0);

    v_uv = a_pos_uv.zw;
    v_color = a_color;
    v_local_half = a_local_half;
    v_params = a_params;
}
"#;

/// `v_params.x`: corner radius in px (`0.0` disables clip); `v_params.y > 0.5`: single-channel glyph mask.
pub const TEXTURED_QUAD_FRAG_GLSL_100: &str = r#"#version 100
precision mediump float;

#ifndef GLYPH_ALPHA
#define GLYPH_ALPHA(t) ((t).a)
#endif

uniform sampler2D u_tex;

varying highp vec2 v_uv;
varying lowp vec4 v_color;
varying mediump vec4 v_local_half;
varying mediump vec2 v_params;

void main() {
    lowp vec4 texel = texture2D(u_tex, v_uv);
    if (v_params.y > 0.5) {
        lowp float a = v_color.a * GLYPH_ALPHA(texel);
        gl_FragColor = vec4(v_color.rgb * a, a);
        return;
    }

    lowp vec4 out_col = texel * v_color;
    mediump float radius = v_params.x;
    if (radius > 0.05) {
        mediump vec2 half_size = v_local_half.zw;
        mediump float r = min(radius, min(half_size.x, half_size.y));
        mediump vec2 q = abs(v_local_half.xy) - half_size + vec2(r);
        if (q.x > 0.0 && q.y > 0.0) {
            out_col.a *= clamp(0.5 - (length(q) - r) * 0.77, 0.0, 1.0);
        }
    }

    out_col.rgb *= out_col.a;
    gl_FragColor = out_col;
}
"#;

pub fn adapt_glsl_source(source_glsl_100: &str, stage: ShaderStage, target: GlslTarget) -> String {
    if target == GlslTarget::Gles100 {
        return source_glsl_100.to_string();
    }

    let mut out = String::with_capacity(source_glsl_100.len() + 256);
    match target {
        GlslTarget::Gles100 => unreachable!(),
        GlslTarget::Desktop120 => {
            out.push_str(
                "#version 120\n#define GL_FRAGMENT_PRECISION_HIGH 1\n#define lowp\n#define mediump\n#define highp\n",
            );
        }
        GlslTarget::Desktop150Core => {
            out.push_str(
                "#version 150\n#define GL_FRAGMENT_PRECISION_HIGH 1\n#define lowp\n#define mediump\n#define highp\n",
            );
            match stage {
                ShaderStage::Vertex => {
                    out.push_str("#define attribute in\n#define varying out\n");
                }
                ShaderStage::Fragment => {
                    out.push_str(
                        "#define varying in\n#define texture2D texture\n#define GLYPH_ALPHA(t) ((t).r)\nout vec4 frag_color;\n#define gl_FragColor frag_color\n",
                    );
                }
            }
        }
    }

    for line in source_glsl_100.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("#version ") && !trimmed.starts_with("precision ") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct SdfRectProgram {
    pub program: GLuint,
    pub u_canvas_size: GLint,
}

#[derive(Clone, Copy, Debug)]
pub struct TexturedQuadProgram {
    pub program: GLuint,
    pub u_canvas_size: GLint,
    pub u_tex: GLint,
    pub u_glyph_red_channel: GLint,
}

pub const SDF_ATTRIB_BINDINGS: &[(GLuint, &str)] = &[
    (0, "a_rect"),
    (1, "a_geom"),
    (2, "a_effects"),
    (3, "a_color_start"),
    (4, "a_color_end"),
    (5, "a_border_color"),
    (6, "a_grad_dir"),
    (7, "a_glow_color"),
];

pub const TEX_ATTRIB_BINDINGS: &[(GLuint, &str)] = &[
    (0, "a_pos_uv"),
    (1, "a_color"),
    (2, "a_local_half"),
    (3, "a_params"),
];

#[derive(Debug)]
pub struct ShaderSuite {
    pub sdf: SdfRectProgram,
    pub textured: TexturedQuadProgram,
    pub active_target: GlslTarget,
}

impl ShaderSuite {
    pub fn new(gl: &GlApi) -> Result<Self, GlError> {
        let candidates: &[GlslTarget] = match gl.flavor() {
            GlFlavor::Gles2 => &[GlslTarget::Gles100],
            GlFlavor::DesktopGl21 => &[GlslTarget::Desktop120, GlslTarget::Desktop150Core],
            GlFlavor::DesktopGlCore => &[GlslTarget::Desktop150Core, GlslTarget::Desktop120],
        };

        let mut last_err = None;
        for &target in candidates {
            match Self::compile_for_target(gl, target) {
                Ok(suite) => return Ok(suite),
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.expect("at least one GLSL target"))
    }

    fn compile_for_target(gl: &GlApi, target: GlslTarget) -> Result<Self, GlError> {
        let sdf_vs_src = adapt_glsl_source(SDF_RECT_VERT_GLSL_100, ShaderStage::Vertex, target);
        let sdf_fs_src = adapt_glsl_source(SDF_RECT_FRAG_GLSL_100, ShaderStage::Fragment, target);
        let sdf_vs = gl.compile_shader(GL_VERTEX_SHADER, "sdf_vertex", &sdf_vs_src)?;
        let sdf_fs = match gl.compile_shader(GL_FRAGMENT_SHADER, "sdf_fragment", &sdf_fs_src) {
            Ok(fs) => fs,
            Err(err) => {
                gl.delete_shader(sdf_vs);
                return Err(err);
            }
        };
        let sdf_prog = gl.link_program(sdf_vs, sdf_fs, SDF_ATTRIB_BINDINGS)?;
        let sdf = SdfRectProgram {
            program: sdf_prog,
            u_canvas_size: gl.get_uniform_location(sdf_prog, "u_canvas_size"),
        };

        let tex_vs_src =
            adapt_glsl_source(TEXTURED_QUAD_VERT_GLSL_100, ShaderStage::Vertex, target);
        let tex_fs_src =
            adapt_glsl_source(TEXTURED_QUAD_FRAG_GLSL_100, ShaderStage::Fragment, target);
        let tex_vs = match gl.compile_shader(GL_VERTEX_SHADER, "tex_vertex", &tex_vs_src) {
            Ok(vs) => vs,
            Err(err) => {
                gl.delete_program(sdf_prog);
                return Err(err);
            }
        };
        let tex_fs = match gl.compile_shader(GL_FRAGMENT_SHADER, "tex_fragment", &tex_fs_src) {
            Ok(fs) => fs,
            Err(err) => {
                gl.delete_shader(tex_vs);
                gl.delete_program(sdf_prog);
                return Err(err);
            }
        };
        let tex_prog = match gl.link_program(tex_vs, tex_fs, TEX_ATTRIB_BINDINGS) {
            Ok(p) => p,
            Err(err) => {
                gl.delete_program(sdf_prog);
                return Err(err);
            }
        };
        let textured = TexturedQuadProgram {
            program: tex_prog,
            u_canvas_size: gl.get_uniform_location(tex_prog, "u_canvas_size"),
            u_tex: gl.get_uniform_location(tex_prog, "u_tex"),
            u_glyph_red_channel: gl.get_uniform_location(tex_prog, "u_glyph_red_channel"),
        };

        Ok(Self {
            sdf,
            textured,
            active_target: target,
        })
    }

    pub fn destroy(&mut self, gl: &GlApi) {
        gl.delete_program(self.sdf.program);
        gl.delete_program(self.textured.program);
        self.sdf.program = 0;
        self.textured.program = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_shaders_are_strict_glsl_100_within_gles2_varying_limits() {
        for src in [
            SDF_RECT_VERT_GLSL_100,
            SDF_RECT_FRAG_GLSL_100,
            TEXTURED_QUAD_VERT_GLSL_100,
            TEXTURED_QUAD_FRAG_GLSL_100,
        ] {
            assert!(src.starts_with("#version 100\n"));
            let varyings = src
                .lines()
                .filter(|l| l.trim_start().starts_with("varying "))
                .count();
            assert!(
                varyings <= 8,
                "GLES 2.0 guarantees only 8 varying vectors; got {varyings}"
            );
        }
        for frag_src in [SDF_RECT_FRAG_GLSL_100, TEXTURED_QUAD_FRAG_GLSL_100] {
            assert!(frag_src.contains("precision mediump float;"));
        }
    }

    #[test]
    fn desktop_120_adapter_rewrites_header_and_strips_precision_lines() {
        let adapted = adapt_glsl_source(
            TEXTURED_QUAD_FRAG_GLSL_100,
            ShaderStage::Fragment,
            GlslTarget::Desktop120,
        );
        assert!(adapted.starts_with("#version 120\n"));
        assert!(!adapted.contains("#version 100"));
        assert!(!adapted.contains("precision highp float;"));
        assert!(!adapted.contains("precision mediump float;"));
        assert!(adapted.contains("#define GL_FRAGMENT_PRECISION_HIGH 1"));
        assert!(adapted.contains("#define mediump"));
        assert!(adapted.contains("texture2D(u_tex, v_uv)"));
        assert!(adapted.contains("gl_FragColor = out_col;"));

        let adapted_150 = adapt_glsl_source(
            SDF_RECT_FRAG_GLSL_100,
            ShaderStage::Fragment,
            GlslTarget::Desktop150Core,
        );
        assert!(adapted_150.starts_with("#version 150\n"));
        assert!(adapted_150.contains("#define GL_FRAGMENT_PRECISION_HIGH 1"));
        assert!(!adapted_150.contains("precision highp float;"));
        assert!(!adapted_150.contains("precision mediump float;"));
    }

    #[test]
    fn shader_suite_compiles_on_gles2_and_desktop_headless_mocks() {
        for (flavor, expected_target, header) in [
            (GlFlavor::Gles2, GlslTarget::Gles100, "#version 100\n"),
            (
                GlFlavor::DesktopGl21,
                GlslTarget::Desktop120,
                "#version 120\n",
            ),
        ] {
            let (gl, st) = GlApi::headless_mock(flavor);
            let mut suite = ShaderSuite::new(&gl).unwrap();
            assert_eq!(suite.active_target, expected_target);
            assert!(st.lock().unwrap().compiled_shaders[0].starts_with(header));
            suite.destroy(&gl);
        }
    }
}

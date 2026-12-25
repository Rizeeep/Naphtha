//! The geometry shader that gives a pixel program translated without barycentrics
//! (`lower::set_emulate_barycentrics`: an Intel Arc card without them) what it reads in their place
//! when the title draws it after a vertex shader of its own: the corner weights
//! (`lower::EMULATED_BARYCENTRICS`, column c 1 at corner c and 0 at the others) and
//! corners 0, 1 and 2 of constant inputs (`lower::EMULATED_CORNER`), each written to all
//! three vertices so it reaches every pixel as it is. Each triangle comes in and goes out
//! as it is, its vertices in their order, as `lower::barycentric` orders the corners.
//!
//! Ported from larp 1.4 (#6591, `daa8e617`; GPL-3.0): see NOTICE.md.
//!
//! Its outputs are the pixel program's inputs, register for register, each taken from
//! the vertex shader's output of the same semantic; its inputs are the vertex shader's
//! outputs.

use super::bitcode::{Attr, V};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC, u32_at};

/// The scalars a geometry shader may emit per invocation (vertices times output components).
const MAX_SCALARS: u32 = 1024;

/// Where an output's columns come from.
#[derive(Clone, Copy)]
enum Src {
    /// The vertex shader's output `id` from column `col` on, at each vertex.
    Pass {
        id: usize,
        col: u8,
    },
    /// Corner `k` of the vertex shader's output `id` from column `col` on, at every vertex.
    Corner {
        k: usize,
        id: usize,
        col: u8,
    },
    /// Column c is 1 at vertex c.
    Weights,
    /// The triangle's number.
    Primitive,
    Zero,
}

/// The geometry shader (a DXIL container) between the translated vertex shader `vs` and
/// pixel shader `ps` (both as [`super::HostShader::dxil`]), for a pixel shader that reads
/// emulated barycentrics. An error where the two do not link through it.
pub fn barycentric_gs(vs: &[u8], ps: &[u8]) -> Result<Vec<u8>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    let sig = |dxil: &[u8], fourcc| -> Result<Vec<SigElement>, ShaderError> {
        let c = Container::parse(dxil)?;
        match c.part(fourcc) {
            Some(part) => super::signature(part.data),
            None => Ok(Vec::new()),
        }
    };
    let mut inputs = sig(vs, FourCC::OSG1)?;
    let ps_inputs = sig(ps, FourCC::ISG1)?;
    let interps = Container::parse(ps)?
        .part(FourCC::PSV0)
        .map(|p| psv_input_interps(p.data))
        .unwrap_or_default();
    if inputs.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a vertex shader output without a register"));
    }
    for e in &mut inputs {
        // Interpolation as `emit_program` declares a vertex shader's outputs; a geometry
        // shader's inputs carry the same modes (as `rect::build`).
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
        e.usage = (1 << e.cols) - 1;
    }
    // One mode a row (DXIL's packing rule; a geometry shader's inputs are not interpolated):
    // constant in a row with an integer (whose only valid mode it is), else the row's first.
    for k in 0..inputs.len() {
        let row = inputs[k].row;
        let mode = if inputs
            .iter()
            .any(|o| o.row == row && o.kind == 0 && o.comp != 9)
        {
            1
        } else {
            inputs
                .iter()
                .find(|o| o.row == row)
                .map_or(inputs[k].interp, |o| o.interp)
        };
        if inputs[k].kind == 0 {
            inputs[k].interp = mode;
        }
    }
    let Some(position) = inputs.iter().position(|e| e.kind == 3) else {
        return Err(unsupported("a vertex shader without a position"));
    };

    // The vertex shader's output holding column `col` of semantic `of`.
    let find = |of: &SigElement, col: u8| {
        inputs.iter().enumerate().find_map(|(id, o)| {
            let same = if of.kind == 0 {
                o.kind == 0 && o.name == of.name && o.index == of.index
            } else {
                o.kind == of.kind && o.index == of.index
            };
            (same && col >= o.col && col < o.col + o.cols).then(|| (id, col - o.col))
        })
    };
    let mut outputs: Vec<(SigElement, Src)> = Vec::new();
    let mut described: Vec<bool> = Vec::new();
    for pi in ps_inputs.iter().filter(|e| e.row.is_some()) {
        let mode = interps
            .iter()
            .find(|&&(r, c, k, _)| Some(r) == pi.row && c == pi.col && k == pi.kind)
            .map(|&(_, _, _, m)| m);
        let corner = (pi.kind == 0)
            .then(|| pi.name.strip_prefix(super::lower::EMULATED_CORNER))
            .flatten()
            .and_then(|rest| {
                let (k, name) = rest.split_once('_')?;
                let k: usize = k.parse().ok().filter(|k| (0..=2).contains(k))?;
                Some((
                    k,
                    SigElement {
                        name: name.into(),
                        ..pi.clone()
                    },
                ))
            });
        let (src, interp) = if pi.kind == 0 && pi.name == super::lower::EMULATED_BARYCENTRICS {
            (Src::Weights, mode.unwrap_or(pi.interp.max(2)))
        } else if let Some((k, of)) = corner {
            let src = find(&of, of.col).map_or(Src::Zero, |(id, col)| Src::Corner { k, id, col });
            (src, 1)
        } else if pi.kind == 10 {
            (Src::Primitive, 1)
        } else if matches!(pi.kind, 0 | 3 | 4 | 5 | 6 | 7) {
            let src = find(pi, pi.col).map_or(Src::Zero, |(id, col)| Src::Pass { id, col });
            let fallback = if pi.kind == 3 { 4 } else { pi.interp };
            (src, mode.unwrap_or(fallback))
        } else {
            continue;
        };
        outputs.push((
            SigElement {
                interp,
                usage: (1 << pi.cols) - 1,
                ..pi.clone()
            },
            src,
        ));
        described.push(mode.is_some());
    }
    // Elements packed in one row share its interpolation: one the pixel program's PSV does
    // not describe takes that of one it does.
    for k in 0..outputs.len() {
        if described[k] {
            continue;
        }
        let (row, kind) = (outputs[k].0.row, outputs[k].0.kind);
        if let Some(mode) = (0..outputs.len())
            .find(|&j| described[j] && outputs[j].0.row == row && outputs[j].0.kind == kind)
            .map(|j| outputs[j].0.interp)
        {
            outputs[k].0.interp = mode;
        }
    }
    // The rasterizer needs the position whether or not the pixel program reads it.
    if !outputs.iter().any(|(e, _)| e.kind == 3) {
        let row = outputs
            .iter()
            .filter_map(|(e, _)| e.row)
            .map(|r| r + 1)
            .max()
            .unwrap_or(0);
        let e = SigElement {
            row: Some(row),
            col: 0,
            ..inputs[position].clone()
        };
        outputs.push((
            e,
            Src::Pass {
                id: position,
                col: 0,
            },
        ));
    }
    let scalars: u32 = outputs.iter().map(|(e, _)| u32::from(e.cols)).sum();
    if scalars * 3 > MAX_SCALARS {
        return Err(unsupported(
            "more pixel inputs than a geometry shader emits for a triangle",
        ));
    }

    let mut s = Shader::new(false);
    s.geometry = Some(Geometry { max_vertices: 3 });
    s.inputs = inputs;
    s.outputs = outputs.iter().map(|(e, _)| e.clone()).collect();
    let b = s.entry;
    let primitive = outputs
        .iter()
        .any(|(_, src)| matches!(src, Src::Primitive))
        .then(|| s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]));
    let stream = s.m.i8(0);
    for vertex in 0..3u32 {
        for (out, (e, src)) in outputs.iter().enumerate() {
            let float = e.comp == 9;
            for c in 0..e.cols {
                let value = match *src {
                    Src::Pass { id, col } => column(&mut s, id, col + c, vertex, float),
                    Src::Corner { k, id, col } => column(&mut s, id, col + c, k as u32, float),
                    Src::Weights => s.m.f32(if u32::from(c) == vertex {
                        1f32.to_bits()
                    } else {
                        0
                    }),
                    Src::Primitive => primitive.unwrap_or_else(|| s.m.i32(0)),
                    Src::Zero => {
                        if float {
                            s.m.f32(0)
                        } else {
                            s.m.i32(0)
                        }
                    }
                };
                let name = if float {
                    "storeOutput.f32"
                } else {
                    "storeOutput.i32"
                };
                let args = [s.m.i32(out as u32), s.m.i32(0), s.m.i8(c), value];
                s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
    }
    s.op(b, "cutStream", Attr::NoUnwind, s.t.void, 98, &[stream]);
    s.m.terminate(b, super::bitcode::Term::Ret);
    Ok(s.finish())
}

/// Column `col` of the vertex shader's output `id` at `vertex`, as the output's type
/// (`float`): a column past the element's reads zero.
fn column(s: &mut Shader, id: usize, col: u8, vertex: u32, float: bool) -> V {
    let e = &s.inputs[id];
    if col >= e.cols {
        return if float { s.m.f32(0) } else { s.m.i32(0) };
    }
    let input_float = e.comp == 9;
    let (name, ty) = if input_float {
        ("loadInput.f32", s.t.f32)
    } else {
        ("loadInput.i32", s.t.i32)
    };
    let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), s.m.i32(vertex)];
    let entry = s.entry;
    let v = s.op(entry, name, Attr::ReadNone, ty, 4, &args);
    match (input_float, float) {
        (true, false) => s.m.cast(entry, super::bitcode::Cast::Bitcast, v, s.t.i32),
        (false, true) => s.m.cast(entry, super::bitcode::Cast::Bitcast, v, s.t.f32),
        _ => v,
    }
}

/// Whether the translated pixel shader `ps` reads emulated barycentrics or corners (inputs
/// of ours a title vertex shader does not write; [`barycentric_gs`] does).
pub fn reads_emulated_barycentrics(ps: &[u8]) -> bool {
    let Ok(c) = Container::parse(ps) else {
        return false;
    };
    let Some(Ok(inputs)) = c.part(FourCC::ISG1).map(|p| super::signature(p.data)) else {
        return false;
    };
    inputs.iter().any(|e| {
        e.kind == 0
            && (e.name == super::lower::EMULATED_BARYCENTRICS
                || e.name.starts_with(super::lower::EMULATED_CORNER))
    })
}

/// Reads `(row, col, kind, interp)` tuples for `PSV0` input signature elements.
fn psv_input_interps(psv: &[u8]) -> Vec<(u32, u8, u8, u8)> {
    let Ok(info_size) = u32_at(psv, 0).map(|n| n as usize) else {
        return Vec::new();
    };
    if info_size < 32 || psv.len() < 4 + info_size {
        return Vec::new();
    }
    let input_count = usize::from(psv[4 + 28]);
    let mut at = 4 + info_size;
    let Ok(binding_count) = u32_at(psv, at).map(|n| n as usize) else {
        return Vec::new();
    };
    at += 4;
    if binding_count > 0 {
        let Ok(entry_size) = u32_at(psv, at).map(|n| n as usize) else {
            return Vec::new();
        };
        at += 4;
        at = match binding_count
            .checked_mul(entry_size)
            .and_then(|n| at.checked_add(n))
        {
            Some(next) if next <= psv.len() => next,
            _ => return Vec::new(),
        };
    }
    let Ok(string_bytes) = u32_at(psv, at).map(|n| n as usize) else {
        return Vec::new();
    };
    at += 4;
    if at + string_bytes > psv.len() {
        return Vec::new();
    }
    at += string_bytes;
    let Ok(indices_count) = u32_at(psv, at).map(|n| n as usize) else {
        return Vec::new();
    };
    at += 4;
    if at + indices_count * 4 > psv.len() {
        return Vec::new();
    }
    at += indices_count * 4;
    if at + 4 > psv.len() {
        return Vec::new();
    }
    let Ok(elem_size) = u32_at(psv, at).map(|n| n as usize) else {
        return Vec::new();
    };
    at += 4;
    if elem_size < 14 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for k in 0..input_count {
        let Some(e) = psv.get(at + k * elem_size..at + (k + 1) * elem_size) else {
            break;
        };
        let alloc = e[10];
        if alloc & 0x40 == 0 {
            continue;
        }
        let row = u32::from(e[9]);
        let col = (alloc >> 4) & 3;
        let kind = e[11];
        let interp = e[13];
        out.push((row, col, kind, interp));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::bitcode::{Attr, Bin, Term};
    use super::super::container::SigElement;
    use super::super::shader::Shader;
    use super::{barycentric_gs, reads_emulated_barycentrics};
    use crate::dxbc::{Container, FourCC};

    fn element(name: &str, kind: u8, interp: u8, row: u32, cols: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index: 0,
            kind,
            comp: 9,
            interp,
            row: Some(row),
            col: 0,
            cols,
            usage: (1 << cols) - 1,
            half: false,
        }
    }

    /// A title-like vertex shader: a position and `TEXCOORD0`, no inputs of ours.
    fn vertex() -> Vec<u8> {
        let mut s = Shader::new(false);
        s.outputs = vec![
            element("SV_Position", 3, 4, 0, 4),
            element("TEXCOORD", 0, 2, 1, 4),
        ];
        let b = s.entry;
        for out in 0..2u32 {
            for c in 0..4u8 {
                let args = [
                    s.m.i32(out),
                    s.m.i32(0),
                    s.m.i8(c),
                    s.m.f32(0.5f32.to_bits()),
                ];
                s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        s.m.terminate(b, Term::Ret);
        s.finish()
    }

    /// A pixel shader that reads column 0 of each of `inputs` and writes their sum.
    fn pixel(inputs: Vec<SigElement>) -> Vec<u8> {
        let mut s = Shader::new(true);
        s.outputs = vec![SigElement {
            interp: 0,
            ..element("SV_Target", 16, 0, 0, 4)
        }];
        let count = inputs.len();
        s.inputs = inputs;
        let b = s.entry;
        let mut sum = s.m.f32(0);
        for id in 0..count {
            let args = [
                s.m.i32(id as u32),
                s.m.i32(0),
                s.m.i8(0),
                s.m.undef(s.t.i32),
            ];
            let v = s.op(b, "loadInput.f32", Attr::ReadNone, s.t.f32, 4, &args);
            sum = s.m.bin(b, Bin::Add, sum, v);
        }
        for c in 0..4u8 {
            let args = [s.m.i32(0), s.m.i32(0), s.m.i8(c), sum];
            s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
        }
        s.m.terminate(b, Term::Ret);
        s.finish()
    }

    /// What a pixel shader translated with emulated barycentrics reads: the weights and
    /// corners 0, 1 and 2 of a constant input.
    fn emulated_inputs() -> Vec<SigElement> {
        vec![
            element("SV_Position", 3, 4, 0, 4),
            element("TEXCOORD", 0, 1, 1, 4),
            element(super::super::lower::EMULATED_BARYCENTRICS, 0, 2, 2, 3),
            element(
                &format!("{}0_TEXCOORD", super::super::lower::EMULATED_CORNER),
                0,
                1,
                3,
                4,
            ),
            element(
                &format!("{}1_TEXCOORD", super::super::lower::EMULATED_CORNER),
                0,
                1,
                4,
                4,
            ),
            element(
                &format!("{}2_TEXCOORD", super::super::lower::EMULATED_CORNER),
                0,
                1,
                5,
                4,
            ),
        ]
    }

    fn signature(dxil: &[u8], part: FourCC) -> Vec<SigElement> {
        let c = Container::parse(dxil).expect("container");
        super::super::signature(c.part(part).expect("signature part").data).expect("signature")
    }

    /// Validates with `dxil.dll` where there is one (`SUSPECT_DXIL` names it: then it must load).
    fn validate(dxil: &[u8]) {
        let path = super::super::validator::Validator::default_path();
        let loaded = super::super::validator::Validator::load(path.as_deref());
        if std::env::var_os("SUSPECT_DXIL").is_some() {
            assert!(
                loaded.is_ok(),
                "SUSPECT_DXIL names a validator that does not load"
            );
        }
        if let Ok(mut v) = loaded {
            let mut copy = dxil.to_vec();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
    }

    #[test]
    fn a_pixel_shader_reading_emulated_barycentrics_is_recognised() {
        assert!(reads_emulated_barycentrics(&pixel(emulated_inputs())));
        let plain = vec![
            element("SV_Position", 3, 4, 0, 4),
            element("TEXCOORD", 0, 2, 1, 4),
        ];
        assert!(!reads_emulated_barycentrics(&pixel(plain)));
    }

    #[test]
    fn the_geometry_stage_writes_every_pixel_input_and_reads_the_vertex_outputs() {
        let (vs, ps) = (vertex(), pixel(emulated_inputs()));
        let gs = barycentric_gs(&vs, &ps).expect("geometry stage");
        validate(&gs);
        let outputs = signature(&gs, FourCC::OSG1);
        for wanted in signature(&ps, FourCC::ISG1) {
            assert!(
                outputs.iter().any(|o| o.name == wanted.name
                    && o.kind == wanted.kind
                    && o.row == wanted.row
                    && o.cols == wanted.cols),
                "no output for the pixel input {} (row {:?})",
                wanted.name,
                wanted.row
            );
        }
        let inputs = signature(&gs, FourCC::ISG1);
        assert_eq!(inputs.len(), 2, "the vertex shader's two outputs come in");
        assert!(inputs.iter().any(|e| e.kind == 3));
    }

    #[test]
    fn a_vertex_shader_without_a_position_is_refused() {
        let mut s = Shader::new(false);
        s.outputs = vec![element("TEXCOORD", 0, 2, 0, 4)];
        let b = s.entry;
        for c in 0..4u8 {
            let args = [s.m.i32(0), s.m.i32(0), s.m.i8(c), s.m.f32(0)];
            s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
        }
        s.m.terminate(b, Term::Ret);
        assert!(barycentric_gs(&s.finish(), &pixel(emulated_inputs())).is_err());
    }

    /// A vertex output packed at a later column than the pixel input of the same semantic
    /// starts at: no column of it matches, and looking does not compute the column's offset
    /// in the output (`u8` subtraction, an overflow panic where overflow is checked).
    #[test]
    fn a_pixel_input_below_the_vertex_outputs_column_is_not_matched() {
        let mut s = Shader::new(false);
        s.outputs = vec![
            element("SV_Position", 3, 4, 0, 4),
            SigElement {
                col: 2,
                ..element("TEXCOORD", 0, 2, 1, 2)
            },
        ];
        let b = s.entry;
        for (out, cols) in [(0u32, 4u8), (1, 2)] {
            for c in 0..cols {
                let args = [
                    s.m.i32(out),
                    s.m.i32(0),
                    s.m.i8(c),
                    s.m.f32(0.5f32.to_bits()),
                ];
                s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        s.m.terminate(b, Term::Ret);
        let ps = pixel(vec![
            element("SV_Position", 3, 4, 0, 4),
            element("TEXCOORD", 0, 2, 1, 2),
        ]);
        let gs = barycentric_gs(&s.finish(), &ps).expect("geometry stage");
        validate(&gs);
    }

    /// A console pixel program translated with barycentrics emulated links through the
    /// geometry stage with a vertex shader; natively it needs none.
    mod translated {
        use super::super::super::bitcode::{Attr, Term};
        use super::super::super::container::SigElement;
        use super::super::super::shader::Shader;
        use super::super::super::lower;
        use super::super::{barycentric_gs, reads_emulated_barycentrics};
        use super::validate;
        use crate::native::{HwStage, NativeProgram, PsInput, StageIo, Usage};
        use crate::{io, ir, resource, structure};

        const S_ENDPGM: u32 = 0xBF81_0000;

        /// VINTRP `op vdst, vsrc, attr<attr>.<chan>` (`vsrc` the parameter for
        /// `v_interp_mov_f32`: 0 P10, 1 P20, 2 P0).
        const fn vintrp(op: u32, vdst: u32, vsrc: u32, attr: u32, chan: u32) -> u32 {
            0x32 << 26 | vdst << 18 | op << 16 | attr << 10 | chan << 8 | vsrc
        }

        fn element(name: &str, kind: u8, comp: u8, interp: u8, row: u32) -> SigElement {
            SigElement {
                name: name.into(),
                index: 0,
                kind,
                comp,
                interp,
                row: Some(row),
                col: 0,
                cols: 4,
                usage: 15,
                half: false,
            }
        }

        /// The console pixel program, translated with barycentrics emulated or not, its
        /// attribute declared of component type `comp` (9 float, 5 uint):
        ///
        /// ```text
        /// v_interp_p1_f32  v2, v0, attr0.x
        /// v_interp_p2_f32  v2, v1, attr0.x
        /// v_interp_mov_f32 v3, p10, attr0.y
        /// v_interp_mov_f32 v4, p20, attr0.y
        /// v_interp_mov_f32 v5, p0, attr0.z
        /// exp mrt0 v2, v3, v4, v5 done vm
        /// ```
        fn translated_pixel(comp: u8, emulated: bool) -> Vec<u8> {
            let words = [
                vintrp(0, 2, 0, 0, 0),
                vintrp(1, 2, 1, 0, 0),
                vintrp(2, 3, 0, 0, 1),
                vintrp(2, 4, 1, 0, 1),
                vintrp(2, 5, 2, 0, 2),
                0xF800_180F,
                0x0504_0302,
                S_ENDPGM,
            ];
            let native = NativeProgram {
                stage: HwStage::Ps,
                wave64: false,
                vgprs: 8,
                layout: Vec::new(),
                used: Vec::new(),
                io: StageIo::Ps {
                    inputs: vec![PsInput {
                        usage: Usage::Generic,
                        row: 1,
                        mask: 0xF,
                        attr: 0,
                        flat: false,
                        fp16: false,
                        pack2: false,
                        row2: 0,
                    }],
                    // The perspective centre's i and j in v0 and v1.
                    input_addr: 1 << 1,
                    db_shader_control: 0,
                    cb_shader_mask: 0xf,
                    patches: Vec::new(),
                },
                code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            };
            let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
            let st = structure::structure(&p).expect("structure");
            let res = resource::track(&p, &native.layout, native.stage, Some(&st))
                .expect("resource::track");
            let stage_io = io::raise(&p, &native).expect("io::raise");
            let inputs = vec![
                SigElement {
                    usage: 0,
                    ..element("SV_Position", 3, 9, 4, 0)
                },
                SigElement {
                    usage: 0,
                    ..element("TEXCOORD", 0, comp, 2, 1)
                },
            ];
            let target = SigElement {
                interp: 0,
                ..element("SV_Target", 16, 9, 0, 0)
            };
            lower::TEST_EMULATE_BARYCENTRICS.set(Some(emulated));
            let lowered = lower::lower(&lower::Parts {
                native: &native,
                p: &p,
                st: &st,
                io: &stage_io,
                res: &res,
                inputs,
                outputs: vec![target],
                prims: Vec::new(),
                mesh_stride: 0,
            });
            lower::TEST_EMULATE_BARYCENTRICS.set(None);
            let l = lowered.expect("lower");
            validate(&l.dxil);
            l.dxil
        }

        /// A vertex shader passing its position (row 0) and value (row 1, component type
        /// `comp`) through.
        fn passing_vertex(comp: u8) -> Vec<u8> {
            let mut s = Shader::new(false);
            s.inputs = vec![
                element("POSITION", 0, 9, 0, 0),
                element("VALUE", 0, comp, 0, 1),
            ];
            s.outputs = vec![
                element("SV_Position", 3, 9, 4, 0),
                element("TEXCOORD", 0, comp, 0, 1),
            ];
            let b = s.entry;
            for id in 0..2u32 {
                let (suffix, ty) = if id == 1 && comp != 9 {
                    (".i32", s.t.i32)
                } else {
                    (".f32", s.t.f32)
                };
                for c in 0..4u8 {
                    let args = [s.m.i32(id), s.m.i32(0), s.m.i8(c), s.m.undef(s.t.i32)];
                    let v = s.op(
                        b,
                        &format!("loadInput{suffix}"),
                        Attr::ReadNone,
                        ty,
                        4,
                        &args,
                    );
                    let args = [s.m.i32(id), s.m.i32(0), s.m.i8(c), v];
                    s.op(
                        b,
                        &format!("storeOutput{suffix}"),
                        Attr::NoUnwind,
                        s.t.void,
                        5,
                        &args,
                    );
                }
            }
            s.m.terminate(b, Term::Ret);
            let dxil = s.finish();
            validate(&dxil);
            dxil
        }

        #[test]
        fn an_emulated_pixel_program_links_through_the_geometry_stage() {
            for comp in [9, 5] {
                let ps = translated_pixel(comp, true);
                assert!(reads_emulated_barycentrics(&ps), "comp {comp}");
                assert!(!reads_emulated_barycentrics(&translated_pixel(comp, false)), "comp {comp}");
                validate(&barycentric_gs(&passing_vertex(comp), &ps).expect("geometry stage"));
            }
        }
    }
}

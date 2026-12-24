#[allow(unused_imports)]
pub use super::*;
#[cfg(test)]
mod audit_tests {
    use super::*;

    // FFI slice/str accessors must return an empty slice on null or zero-length descriptors.
    #[test]
    fn refstr_null_and_empty_is_empty_str() {
        let null = Refstr {
            ptr: core::ptr::null(),
            len: 0,
        };
        assert_eq!(null.as_str(), "");

        // null ptr but nonzero len (garbage from FFI) must also not deref.
        let null_lenful = Refstr {
            ptr: core::ptr::null(),
            len: 5,
        };
        assert_eq!(null_lenful.as_str(), "");

        let s = "hello";
        let good: Refstr = s.into();
        assert_eq!(good.as_str(), "hello");
    }

    #[test]
    fn refstr_vec_ref_null_is_empty_slice() {
        let null = RefstrVecRef {
            ptr: core::ptr::null(),
            len: 3,
        };
        assert!(null.as_slice().is_empty());
    }

    #[test]
    fn u8_vec_ref_null_is_empty_slice() {
        let null = U8VecRef {
            ptr: core::ptr::null(),
            len: 8,
        };
        assert!(null.as_slice().is_empty());

        let data = [1u8, 2, 3];
        let good: U8VecRef = (&data[..]).into();
        assert_eq!(good.as_slice(), &[1, 2, 3]);
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // exact f32 compares are the point: these assert bit-exact round-trips
                            // / lossy-cast values
mod autotest_generated {
    use super::*;

    // Zeroed `GenericGlContext` scaffolding: every field is a `*mut c_void` function pointer,
    // and `gl-context-loader` null-checks before calling, simulating a broken/no-op GL driver.
    fn null_gl() -> Rc<GenericGlContext> {
        // SAFETY: `GenericGlContext` is `repr(C)` and every field is a raw
        // pointer, for which the all-zero bit pattern (null) is valid.
        Rc::new(unsafe { core::mem::zeroed::<GenericGlContext>() })
    }

    fn null_ctx() -> GlContextPtr {
        GlContextPtr::new(RendererType::Software, null_gl())
    }

    fn test_texture(texture_id: GLuint, width: u32, height: u32) -> Texture {
        Texture::create(
            texture_id,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 { width, height },
            ColorU {
                r: 1,
                g: 2,
                b: 3,
                a: 4,
            },
            null_ctx(),
            RawImageFormat::RGBA8,
        )
    }

    const ALL_ATTRIB_TYPES: [VertexAttributeType; 5] = [
        VertexAttributeType::Float,
        VertexAttributeType::Double,
        VertexAttributeType::UnsignedByte,
        VertexAttributeType::UnsignedShort,
        VertexAttributeType::UnsignedInt,
    ];

    const ALL_INDEX_FORMATS: [IndexBufferFormat; 6] = [
        IndexBufferFormat::Points,
        IndexBufferFormat::Lines,
        IndexBufferFormat::LineStrip,
        IndexBufferFormat::Triangles,
        IndexBufferFormat::TriangleStrip,
        IndexBufferFormat::TriangleFan,
    ];

    // Refstr / *VecRef / *VecRefMut FFI slice and string accessors

    #[test]
    fn refstr_roundtrips_unicode_multibyte_and_combining_marks() {
        // Non-ASCII, emoji, and combining marks must survive byte-exactly:
        // `as_str` rebuilds the str via `from_utf8_unchecked` over the raw bytes.
        for s in [
            "\u{1F600}",
            "日本語のテキスト",
            "e\u{0301}\u{0328}combining",
            "\u{0}nul\u{0}embedded\u{0}",
            "\u{FFFD}\u{200B}zero-width",
        ] {
            let r: Refstr = s.into();
            assert_eq!(r.as_str(), s);
            assert_eq!(r.as_str().len(), s.len());
        }
    }

    #[test]
    fn refstr_len_zero_over_nonempty_buffer_is_empty_not_dangling() {
        // len == 0 must short-circuit even when ptr is a perfectly valid buffer.
        let backing = "not empty";
        let r = Refstr {
            ptr: backing.as_ptr(),
            len: 0,
        };
        assert_eq!(r.as_str(), "");
    }

    #[test]
    fn refstr_huge_input_does_not_hang() {
        // 1 MB single-token string: as_str is O(1) (no scan), so this must be instant.
        let huge = "x".repeat(1_000_000);
        let r: Refstr = huge.as_str().into();
        assert_eq!(r.as_str().len(), 1_000_000);
        assert_eq!(r.as_str(), huge.as_str());
    }

    #[test]
    fn refstr_debug_on_null_does_not_panic() {
        let null = Refstr {
            ptr: core::ptr::null(),
            len: usize::MAX,
        };
        // Debug goes through as_str(); a null guard failure here would be UB, not a panic.
        assert_eq!(alloc::format!("{null:?}"), "\"\"");
    }

    #[test]
    fn refstr_clone_preserves_ptr_and_len() {
        let s = "clone me";
        let r: Refstr = s.into();
        let c = r.clone();
        assert_eq!(c.as_str(), s);
        assert!(core::ptr::eq(c.ptr, r.ptr));
        assert_eq!(c.len, r.len);
    }

    #[test]
    fn every_vec_ref_with_null_ptr_and_nonzero_len_is_empty() {
        // The FFI boundary can hand us a null ptr with a garbage (nonzero) len.
        // Forming a slice over null is UB, so every accessor must return empty.
        const GARBAGE_LEN: usize = usize::MAX;

        assert!(RefstrVecRef {
            ptr: core::ptr::null(),
            len: GARBAGE_LEN
        }
        .as_slice()
        .is_empty());
        assert!(GLuintVecRef {
            ptr: core::ptr::null(),
            len: GARBAGE_LEN
        }
        .as_slice()
        .is_empty());
        assert!(GLenumVecRef {
            ptr: core::ptr::null(),
            len: GARBAGE_LEN
        }
        .as_slice()
        .is_empty());
        assert!(U8VecRef {
            ptr: core::ptr::null(),
            len: GARBAGE_LEN
        }
        .as_slice()
        .is_empty());
        assert!(F32VecRef {
            ptr: core::ptr::null(),
            len: GARBAGE_LEN
        }
        .as_slice()
        .is_empty());
        assert!(I32VecRef {
            ptr: core::ptr::null(),
            len: GARBAGE_LEN
        }
        .as_slice()
        .is_empty());

        // ...and the same for the mutable variants through both accessors.
        let mut m64 = GLint64VecRefMut {
            ptr: core::ptr::null_mut(),
            len: GARBAGE_LEN,
        };
        assert!(m64.as_slice().is_empty());
        assert!(m64.as_mut_slice().is_empty());

        let mut mf = GLfloatVecRefMut {
            ptr: core::ptr::null_mut(),
            len: GARBAGE_LEN,
        };
        assert!(mf.as_slice().is_empty());
        assert!(mf.as_mut_slice().is_empty());

        let mut mi = GLintVecRefMut {
            ptr: core::ptr::null_mut(),
            len: GARBAGE_LEN,
        };
        assert!(mi.as_slice().is_empty());
        assert!(mi.as_mut_slice().is_empty());

        let mut mb = GLbooleanVecRefMut {
            ptr: core::ptr::null_mut(),
            len: GARBAGE_LEN,
        };
        assert!(mb.as_slice().is_empty());
        assert!(mb.as_mut_slice().is_empty());

        let mut mu8 = U8VecRefMut {
            ptr: core::ptr::null_mut(),
            len: GARBAGE_LEN,
        };
        assert!(mu8.as_slice().is_empty());
        assert!(mu8.as_mut_slice().is_empty());
    }

    #[test]
    fn vec_refs_roundtrip_from_slice() {
        let u: [GLuint; 3] = [0, 1, u32::MAX];
        assert_eq!(GLuintVecRef::from(&u[..]).as_slice(), &u[..]);

        let e: [GLenum; 2] = [gl::TRIANGLES, u32::MAX];
        assert_eq!(GLenumVecRef::from(&e[..]).as_slice(), &e[..]);

        let b: [u8; 4] = [0, 127, 128, 255];
        assert_eq!(U8VecRef::from(&b[..]).as_slice(), &b[..]);

        let i: [i32; 3] = [i32::MIN, 0, i32::MAX];
        assert_eq!(I32VecRef::from(&i[..]).as_slice(), &i[..]);

        // Empty (but non-null) slices must also come back empty.
        let empty: [u8; 0] = [];
        assert!(U8VecRef::from(&empty[..]).as_slice().is_empty());
    }

    #[test]
    fn f32_vec_ref_preserves_nan_inf_and_subnormals_bit_exactly() {
        // These are pointer casts, not conversions: NaN payloads and -0.0 must
        // survive bit-for-bit (a NaN-normalizing copy would be a real bug).
        let vals: [f32; 6] = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -0.0,
            f32::MIN_POSITIVE / 2.0, // subnormal
            f32::MAX,
        ];
        let r = F32VecRef::from(&vals[..]);
        let got = r.as_slice();
        assert_eq!(got.len(), vals.len());
        for (g, v) in got.iter().zip(vals.iter()) {
            assert_eq!(g.to_bits(), v.to_bits());
        }
        assert!(got[0].is_nan());
        assert!(got[3].is_sign_negative());
    }

    #[test]
    fn glint64_vec_ref_mut_handles_boundary_values() {
        let mut vals: [GLint64; 4] = [i64::MIN, -1, 0, i64::MAX];
        let mut r = GLint64VecRefMut::from(&mut vals[..]);
        assert_eq!(r.as_slice(), &[i64::MIN, -1, 0, i64::MAX]);

        // Writes through as_mut_slice must land in the caller's buffer.
        r.as_mut_slice()[0] = i64::MAX;
        r.as_mut_slice()[3] = i64::MIN;
        assert_eq!(vals, [i64::MAX, -1, 0, i64::MIN]);
    }

    #[test]
    fn mut_vec_refs_write_through_to_the_caller_buffer() {
        let mut floats: [GLfloat; 2] = [0.0, 0.0];
        GLfloatVecRefMut::from(&mut floats[..]).as_mut_slice()[1] = f32::NAN;
        assert!(floats[1].is_nan());

        let mut ints: [GLint; 2] = [0, 0];
        GLintVecRefMut::from(&mut ints[..]).as_mut_slice()[0] = i32::MIN;
        assert_eq!(ints[0], i32::MIN);

        let mut bools: [GLboolean; 2] = [0, 0];
        GLbooleanVecRefMut::from(&mut bools[..]).as_mut_slice()[1] = 255;
        assert_eq!(bools[1], 255);

        let mut bytes: [u8; 3] = [1, 2, 3];
        U8VecRefMut::from(&mut bytes[..]).as_mut_slice()[2] = 0;
        assert_eq!(bytes, [1, 2, 0]);
    }

    #[test]
    fn u8_vec_ref_ord_eq_hash_agree_with_the_underlying_slice() {
        use alloc::collections::BTreeSet;
        use core::hash::{BuildHasher, Hasher};

        let a = [1u8, 2, 3];
        let b = [1u8, 2, 4];
        let ra = U8VecRef::from(&a[..]);
        let rb = U8VecRef::from(&b[..]);

        assert_eq!(ra, U8VecRef::from(&a[..]));
        assert!(ra < rb);
        assert_eq!(ra.cmp(&rb), a[..].cmp(&b[..]));

        // A null ref must compare equal to an empty one (both are the empty slice).
        let null = U8VecRef {
            ptr: core::ptr::null(),
            len: 99,
        };
        let empty: [u8; 0] = [];
        assert_eq!(null, U8VecRef::from(&empty[..]));

        // Hash must be consistent with Eq (equal values -> equal hashes).
        fn hash_of(v: &U8VecRef) -> u64 {
            core::hash::BuildHasherDefault::<TestHasher>::default().hash_one(v)
        }
        #[derive(Default)]
        struct TestHasher(u64);
        impl Hasher for TestHasher {
            fn finish(&self) -> u64 {
                self.0
            }
            fn write(&mut self, bytes: &[u8]) {
                for b in bytes {
                    self.0 = self.0.wrapping_mul(31).wrapping_add(u64::from(*b));
                }
            }
        }
        assert_eq!(hash_of(&ra), hash_of(&U8VecRef::from(&a[..])));
        assert_eq!(hash_of(&null), hash_of(&U8VecRef::from(&empty[..])));

        // Ord must be a total order good enough for a BTreeSet.
        let mut set = BTreeSet::new();
        set.insert(ra.clone());
        set.insert(U8VecRef::from(&a[..]));
        set.insert(rb);
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn refstr_vec_ref_roundtrips_and_maps_back_to_strs() {
        let strs = ["", "a", "\u{1F600}"];
        let refstrs: Vec<Refstr> = strs.iter().map(|s| Refstr::from(*s)).collect();
        let vec_ref = RefstrVecRef::from(&refstrs[..]);
        let got: Vec<&str> = vec_ref.as_slice().iter().map(Refstr::as_str).collect();
        assert_eq!(got, strs);
    }

    // GLsyncPtr

    #[test]
    fn glsync_ptr_roundtrips_null_and_nonnull() {
        let null = GLsyncPtr::new(core::ptr::null());
        assert!(null.clone().get().is_null());
        assert_eq!(alloc::format!("{null:?}"), "0x0");

        // A non-null (never dereferenced) sentinel must round-trip identically.
        let sentinel = usize::MAX as *const c_void;
        let p = GLsyncPtr::new(sentinel);
        assert_eq!(p.clone().get() as usize, usize::MAX);
        assert!(p.run_destructor);
    }

    // shader_with_glsl_version

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_replaces_only_the_first_line() {
        let src = b"#version 150\nbody line 1\nbody line 2";
        let out = shader_with_glsl_version(src, b"#version 300 es\n");
        assert_eq!(out, b"#version 300 es\nbody line 1\nbody line 2".to_vec());
    }

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_empty_src_yields_just_the_version_line() {
        // No newline in src -> body_start = 0 (the map_or default), so the whole
        // (empty) src is kept and only the version line is prepended.
        assert_eq!(
            shader_with_glsl_version(b"", b"#version 150\n"),
            b"#version 150\n".to_vec()
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_src_without_newline_is_kept_whole() {
        // Source without a newline has no first line to strip; prepend the version line intact.
        let out = shader_with_glsl_version(b"void main(){}", b"#version 150\n");
        assert_eq!(out, b"#version 150\nvoid main(){}".to_vec());
    }

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_leading_newline_drops_only_that_newline() {
        let out = shader_with_glsl_version(b"\nrest", b"V\n");
        assert_eq!(out, b"V\nrest".to_vec());
    }

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_empty_version_line_still_strips_first_line() {
        let out = shader_with_glsl_version(b"#version 150\nbody", b"");
        assert_eq!(out, b"body".to_vec());

        // Both empty -> empty, no panic.
        assert!(shader_with_glsl_version(b"", b"").is_empty());
    }

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_is_byte_exact_on_invalid_utf8_and_nul_bytes() {
        // Shader sources are bytes, not str: invalid UTF-8 / NULs must pass
        // through untouched (this is fed straight to glShaderSource).
        let src = b"#version 150\n\xFF\xFE\x00\x80body";
        let out = shader_with_glsl_version(src, b"#version 100\n");
        assert_eq!(out, b"#version 100\n\xFF\xFE\x00\x80body".to_vec());

        // Source containing only invalid UTF-8 bytes without a newline is kept whole.
        let out2 = shader_with_glsl_version(&[0xFF, 0xFE, 0x00], b"V\n");
        assert_eq!(out2, vec![b'V', b'\n', 0xFF, 0xFE, 0x00]);
    }

    #[cfg(feature = "std")]
    #[test]
    fn shader_with_glsl_version_handles_a_1mb_source_without_hanging() {
        let mut src = b"#version 150\n".to_vec();
        src.resize(src.len() + 1_000_000, b'x');
        let out = shader_with_glsl_version(&src, b"#version 300 es\n");
        assert_eq!(out.len(), b"#version 300 es\n".len() + 1_000_000);
        assert!(out.starts_with(b"#version 300 es\n"));
        assert!(out.ends_with(b"xxxx"));
    }

    // glsl_version_candidates

    #[test]
    fn glsl_version_candidates_are_wellformed_and_distinct() {
        for gl_type in [GlType::Gl, GlType::Gles] {
            let candidates = glsl_version_candidates(gl_type);
            assert!(
                !candidates.is_empty(),
                "{gl_type:?} must have at least one candidate or the probe can never succeed"
            );
            for c in candidates {
                // GlContextPtr::new parses these back out with
                // `trim().trim_start_matches("#version ")`, which requires
                // valid UTF-8, the exact prefix, and a trailing newline.
                let s = core::str::from_utf8(c).expect("candidate must be valid UTF-8");
                assert!(s.starts_with("#version "), "{s:?}");
                assert!(s.ends_with('\n'), "{s:?}");
                let parsed = s.trim().trim_start_matches("#version ");
                assert!(!parsed.is_empty(), "{s:?} must parse to a nonempty version");
            }
            // No duplicates: a repeated candidate would just re-probe a known failure.
            for (i, a) in candidates.iter().enumerate() {
                for b in candidates.iter().skip(i + 1) {
                    assert_ne!(a, b, "duplicate candidate in {gl_type:?}");
                }
            }
        }

        // GL and GLES candidate lists must be disjoint (GLES drivers reject `#version 150`).
        for g in glsl_version_candidates(GlType::Gl) {
            assert!(!glsl_version_candidates(GlType::Gles).contains(g));
        }

        // Pin the documented candidate prefixes ("150" for GL, "300 es" for GLES).
        let first_gl = core::str::from_utf8(glsl_version_candidates(GlType::Gl)[0]).unwrap();
        assert_eq!(first_gl.trim().trim_start_matches("#version "), "150");
        let first_es = core::str::from_utf8(glsl_version_candidates(GlType::Gles)[0]).unwrap();
        assert_eq!(first_es.trim().trim_start_matches("#version "), "300 es");
    }

    #[test]
    fn gl_type_from_context_gl_type_is_total() {
        assert_eq!(GlType::from(GlContextGlType::Gl), GlType::Gl);
        assert_eq!(GlType::from(GlContextGlType::GlEs), GlType::Gles);
    }

    // GlContextPtr construction and unusable-driver fallback

    #[test]
    fn gl_context_ptr_software_is_never_usable_and_has_no_shaders() {
        // Documented: "Always `false` for a Software context (which never
        // compiles these shaders)".
        let ctx = GlContextPtr::new(RendererType::Software, null_gl());
        assert!(!ctx.is_gl_usable());
        assert_eq!(ctx.get_svg_shader(), 0);
        assert_eq!(ctx.get_brush_shader(), 0);
        assert_eq!(ctx.get_fxaa_shader(), 0);
        assert_eq!(ctx.get_usable_glsl_version().as_str(), "");
        assert_eq!(ctx.renderer_type, RendererType::Software);
    }

    #[test]
    fn gl_context_ptr_hardware_with_broken_driver_falls_back_instead_of_panicking() {
        // A driver that compiles no shaders must leave program IDs at 0 and report
        // `is_gl_usable() == false` so callers fall back to CPU rendering.
        let ctx = GlContextPtr::new(RendererType::Hardware, null_gl());
        assert!(
            !ctx.is_gl_usable(),
            "a driver that compiles nothing must report is_gl_usable() == false"
        );
        assert_eq!(ctx.get_svg_shader(), 0);
        assert_eq!(ctx.get_brush_shader(), 0);
        assert_eq!(ctx.get_fxaa_shader(), 0);
        assert_eq!(
            ctx.get_usable_glsl_version().as_str(),
            "",
            "glsl_version must be empty when the context is unusable"
        );
    }

    #[test]
    fn gl_context_ptr_get_type_defaults_to_desktop_gl_on_an_empty_version_string() {
        // `get_type()` sniffs `GL_VERSION` for "OpenGL ES" and defaults to desktop `Gl` when empty.
        assert_eq!(null_ctx().get_type(), GlType::Gl);
    }

    #[test]
    fn gl_context_ptr_clone_is_eq_but_distinct_contexts_are_not() {
        // Eq/Ord are identity-based (`as_usize` = the inner Rc address), so a
        // clone must compare equal and two independently created contexts must not.
        let a = null_ctx();
        let clone = a.clone();
        assert_eq!(a, clone);
        assert_eq!(a.cmp(&clone), core::cmp::Ordering::Equal);
        assert_eq!(a.partial_cmp(&clone), Some(core::cmp::Ordering::Equal));

        let b = null_ctx();
        assert_ne!(a, b);
        // Ord must be antisymmetric and consistent with PartialOrd.
        assert_eq!(a.cmp(&b), a.partial_cmp(&b).unwrap());
        assert_eq!(a.cmp(&b).reverse(), b.cmp(&a));

        // The clone must point at the same underlying GL context.
        assert!(Rc::ptr_eq(a.get(), clone.get()));
        assert!(!Rc::ptr_eq(a.get(), b.get()));
    }

    #[test]
    fn gl_context_ptr_gen_family_returns_empty_for_every_n_including_negatives() {
        // Empty GL object lists and negative/extreme counts must return empty slices without panicking.
        let ctx = null_ctx();
        for n in [0, 1, -1, i32::MIN, i32::MAX] {
            assert!(ctx.gen_buffers(n).as_slice().is_empty(), "gen_buffers({n})");
            assert!(
                ctx.gen_textures(n).as_slice().is_empty(),
                "gen_textures({n})"
            );
            assert!(
                ctx.gen_framebuffers(n).as_slice().is_empty(),
                "gen_framebuffers({n})"
            );
            assert!(
                ctx.gen_renderbuffers(n).as_slice().is_empty(),
                "gen_renderbuffers({n})"
            );
            assert!(
                ctx.gen_vertex_arrays(n).as_slice().is_empty(),
                "gen_vertex_arrays({n})"
            );
            assert!(ctx.gen_queries(n).as_slice().is_empty(), "gen_queries({n})");
        }
    }

    #[test]
    fn gl_context_ptr_integer_extremes_do_not_panic() {
        // Offsets/sizes/limits at the boundary of their integer types. These are
        // passed straight through to GL, so the wrapper must not do arithmetic
        // that overflows on the way.
        let ctx = null_ctx();
        let data = [0u8; 4];
        let void_ptr = || GlVoidPtrConst {
            ptr: data.as_ptr().cast(),
            run_destructor: false,
        };

        for offset in [0isize, -1, isize::MIN, isize::MAX] {
            for size in [0isize, -1, isize::MIN, isize::MAX] {
                ctx.buffer_sub_data_untyped(gl::ARRAY_BUFFER, offset, size, void_ptr());
                let _ = ctx.map_buffer_range(gl::ARRAY_BUFFER, offset, size, 0);
            }
        }
        ctx.buffer_data_untyped(gl::ARRAY_BUFFER, isize::MIN, void_ptr(), gl::STATIC_DRAW);

        // usize offset at the extreme (reinterpreted as a byte offset pointer).
        for offset in [0usize, 1, usize::MAX] {
            ctx.tex_sub_image_2d_pbo(
                gl::TEXTURE_2D,
                0,
                0,
                0,
                1,
                1,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                offset,
            );
        }

        ctx.pixel_store_i(gl::PACK_ALIGNMENT, i32::MIN);
        ctx.pixel_store_i(gl::PACK_ALIGNMENT, i32::MAX);
        let _ = ctx.unmap_buffer(gl::ARRAY_BUFFER);
    }

    #[test]
    fn gl_context_ptr_float_extremes_do_not_panic() {
        // NaN / inf / subnormal floats must pass through the f32 wrappers untouched.
        let ctx = null_ctx();
        for v in [
            0.0,
            1.0,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MIN,
            f32::MAX,
        ] {
            ctx.sample_coverage(v, false);
            ctx.sample_coverage(v, true);
            ctx.polygon_offset(v, v);
        }
    }

    #[test]
    fn gl_context_ptr_shader_source_handles_empty_unicode_and_embedded_nuls() {
        // shader_source NUL-terminates each string itself; an already-embedded
        // NUL or multibyte UTF-8 must not panic on the way through.
        let ctx = null_ctx();
        let strings: StringVec = vec![
            AzString::from(String::new()),
            AzString::from("\u{1F600} emoji".to_string()),
            AzString::from("has\u{0}nul".to_string()),
            AzString::from("x".repeat(100_000)),
        ]
        .into();
        ctx.shader_source(0, strings);

        // An empty list of sources must also be fine.
        ctx.shader_source(u32::MAX, Vec::<AzString>::new().into());
    }

    #[test]
    fn gl_context_ptr_read_pixels_sizes_the_buffer_from_the_dimensions() {
        // Only small positive dimensions are safe here: `gl-context-loader::read_pixels` allocates
        // `width as usize * height as usize * bit_depth` before null-checking.
        let ctx = null_ctx();
        let px = ctx.read_pixels(0, 0, 2, 3, gl::RGBA, gl::UNSIGNED_BYTE);
        assert_eq!(
            px.len(),
            2 * 3 * 4,
            "RGBA/UNSIGNED_BYTE = 4 bytes per pixel"
        );

        // A zero-size read is the degenerate-but-safe case.
        assert_eq!(
            ctx.read_pixels(0, 0, 0, 0, gl::RGBA, gl::UNSIGNED_BYTE)
                .len(),
            0
        );
    }

    #[test]
    fn gl_context_ptr_read_pixels_into_buffer_accepts_null_and_undersized_targets() {
        // The destination is caller-owned here (no allocation from the dims), so
        // a null / empty / undersized target must simply no-op.
        let ctx = null_ctx();
        ctx.read_pixels_into_buffer(
            0,
            0,
            4,
            4,
            gl::RGBA,
            gl::UNSIGNED_BYTE,
            U8VecRefMut {
                ptr: core::ptr::null_mut(),
                len: 64,
            },
        );

        let mut small = [0u8; 1];
        ctx.read_pixels_into_buffer(
            0,
            0,
            4,
            4,
            gl::RGBA,
            gl::UNSIGNED_BYTE,
            (&mut small[..]).into(),
        );
        assert_eq!(small, [0u8; 1]);
    }

    #[test]
    fn gl_context_ptr_uniform_getters_accept_null_result_buffers() {
        let ctx = null_ctx();
        ctx.get_uniform_iv(
            0,
            -1,
            GLintVecRefMut {
                ptr: core::ptr::null_mut(),
                len: 16,
            },
        );
        ctx.get_uniform_fv(
            0,
            i32::MIN,
            GLfloatVecRefMut {
                ptr: core::ptr::null_mut(),
                len: 16,
            },
        );

        // ...and real buffers, at extreme locations.
        let mut ints = [0i32; 2];
        ctx.get_uniform_iv(u32::MAX, i32::MAX, (&mut ints[..]).into());
        let mut floats = [0f32; 2];
        ctx.get_uniform_fv(u32::MAX, i32::MAX, (&mut floats[..]).into());
    }

    #[test]
    fn gl_context_ptr_get_uniform_indices_handles_empty_and_null_name_lists() {
        let ctx = null_ctx();
        let empty: &[Refstr] = &[];
        assert!(ctx
            .get_uniform_indices(0, empty.into())
            .as_slice()
            .is_empty());
        assert!(ctx
            .get_uniform_indices(
                0,
                RefstrVecRef {
                    ptr: core::ptr::null(),
                    len: 4,
                },
            )
            .as_slice()
            .is_empty());
    }

    #[test]
    fn gl_context_ptr_delete_family_accepts_empty_and_null_id_lists() {
        // Deleting an empty slice must be a no-op.
        let ctx = null_ctx();
        let empty: &[GLuint] = &[];
        ctx.delete_buffers(empty.into());
        ctx.delete_textures(empty.into());
        ctx.delete_framebuffers(empty.into());
        ctx.delete_renderbuffers(empty.into());
        ctx.delete_vertex_arrays(empty.into());
        ctx.delete_queries(empty.into());

        let null = || GLuintVecRef {
            ptr: core::ptr::null(),
            len: 7,
        };
        ctx.delete_buffers(null());
        ctx.delete_textures(null());
        ctx.delete_framebuffers(null());
        ctx.delete_renderbuffers(null());
        ctx.delete_vertex_arrays(null());
        ctx.delete_queries(null());

        // A real (bogus) id list, incl. 0 and u32::MAX, must also be fine.
        let ids: &[GLuint] = &[0, 1, u32::MAX];
        ctx.delete_buffers(ids.into());
        ctx.delete_textures(ids.into());
    }

    #[test]
    fn gl_context_ptr_draw_buffers_accepts_an_empty_list() {
        let ctx = null_ctx();
        let empty: &[GLenum] = &[];
        ctx.draw_buffers(empty.into());
        ctx.draw_buffers(GLenumVecRef {
            ptr: core::ptr::null(),
            len: 3,
        });
    }

    // VertexAttributeType / VertexAttribute / VertexLayout

    #[test]
    fn vertex_attribute_type_mem_size_matches_the_rust_type_it_names() {
        assert_eq!(
            VertexAttributeType::Float.get_mem_size(),
            core::mem::size_of::<f32>()
        );
        assert_eq!(
            VertexAttributeType::Double.get_mem_size(),
            core::mem::size_of::<f64>()
        );
        assert_eq!(
            VertexAttributeType::UnsignedByte.get_mem_size(),
            core::mem::size_of::<u8>()
        );
        assert_eq!(
            VertexAttributeType::UnsignedShort.get_mem_size(),
            core::mem::size_of::<u16>()
        );
        assert_eq!(
            VertexAttributeType::UnsignedInt.get_mem_size(),
            core::mem::size_of::<u32>()
        );

        // Every size must be nonzero -- a 0 would make get_stride() collapse to 0
        // and silently produce a degenerate vertex layout.
        for t in ALL_ATTRIB_TYPES {
            assert!(t.get_mem_size() > 0, "{t:?}");
        }
    }

    #[test]
    fn vertex_attribute_type_gl_ids_are_distinct_and_nonzero() {
        for (i, a) in ALL_ATTRIB_TYPES.iter().enumerate() {
            assert_ne!(a.get_gl_id(), 0, "{a:?} maps to the GL 'no type' id 0");
            for b in ALL_ATTRIB_TYPES.iter().skip(i + 1) {
                assert_ne!(
                    a.get_gl_id(),
                    b.get_gl_id(),
                    "{a:?} and {b:?} share a GL id -- one of them would upload as the wrong type"
                );
            }
        }
        assert_eq!(VertexAttributeType::Float.get_gl_id(), gl::FLOAT);
        assert_eq!(
            VertexAttributeType::UnsignedByte.get_gl_id(),
            gl::UNSIGNED_BYTE
        );
    }

    #[test]
    fn vertex_attribute_get_stride_at_zero_and_at_the_overflow_boundary() {
        let attr = |ty, item_count| VertexAttribute {
            va_name: AzString::from_const_str("vAttrXY"),
            layout_location: OptionUsize::None,
            attribute_type: ty,
            item_count,
        };

        // Zero items -> zero stride.
        for t in ALL_ATTRIB_TYPES {
            assert_eq!(attr(t, 0).get_stride(), 0, "{t:?}");
        }

        // Exact multiplication for representative counts.
        assert_eq!(attr(VertexAttributeType::Float, 2).get_stride(), 8);
        assert_eq!(attr(VertexAttributeType::Double, 4).get_stride(), 32);
        assert_eq!(attr(VertexAttributeType::UnsignedByte, 3).get_stride(), 3);

        // Largest `item_count` that avoids `mem_size * item_count` overflow in `get_stride()`.
        for t in ALL_ATTRIB_TYPES {
            let max_items = usize::MAX / t.get_mem_size();
            assert_eq!(
                attr(t, max_items).get_stride(),
                max_items * t.get_mem_size(),
                "{t:?} at the overflow boundary"
            );
        }
    }

    #[test]
    fn vertex_layout_stride_is_the_sum_of_its_fields() {
        let attr = |name: &str, ty, item_count| VertexAttribute {
            va_name: AzString::from(name.to_string()),
            layout_location: OptionUsize::None,
            attribute_type: ty,
            item_count,
        };

        // Empty layout: zero fields, zero total stride.
        let empty = VertexLayout {
            fields: VertexAttributeVec::from_const_slice(&[]),
        };
        assert_eq!(
            empty
                .fields
                .iter()
                .map(VertexAttribute::get_stride)
                .sum::<usize>(),
            0
        );

        // vec2<f32> + vec4<u8> = 8 + 4 = 12 bytes per vertex.
        let layout = VertexLayout {
            fields: vec![
                attr("vAttrXY", VertexAttributeType::Float, 2),
                attr("vColor", VertexAttributeType::UnsignedByte, 4),
            ]
            .into(),
        };
        let total: usize = layout.fields.iter().map(VertexAttribute::get_stride).sum();
        assert_eq!(total, 12);

        // Equality/Hash are structural, so an identical layout compares equal.
        assert_eq!(layout, layout.clone());
    }

    #[test]
    fn index_buffer_format_gl_ids_are_distinct() {
        // A collision here would silently draw the wrong primitive.
        for (i, a) in ALL_INDEX_FORMATS.iter().enumerate() {
            for b in ALL_INDEX_FORMATS.iter().skip(i + 1) {
                assert_ne!(a.get_gl_id(), b.get_gl_id(), "{a:?} vs {b:?}");
            }
        }
        assert_eq!(IndexBufferFormat::Points.get_gl_id(), gl::POINTS);
        assert_eq!(
            IndexBufferFormat::TriangleStrip.get_gl_id(),
            gl::TRIANGLE_STRIP
        );
    }

    // Uniform / UniformType

    #[test]
    fn uniform_type_nan_never_equals_itself_so_draw_always_reuploads_it() {
        // `UniformType::Float(NaN)` compares unequal to itself, so `GlShader::draw` always
        // re-uploads NaN uniforms rather than deduplicating them.
        let nan = UniformType::Float(f32::NAN);
        assert_ne!(nan, UniformType::Float(f32::NAN));
        assert_ne!(Some(nan), Some(nan));

        let nan_vec = UniformType::FloatVec4([f32::NAN, 0.0, 0.0, 0.0]);
        assert_ne!(nan_vec, nan_vec);

        // `+0.0` and `-0.0` compare equal, so a sign-only change is deduplicated.
        assert_eq!(UniformType::Float(0.0), UniformType::Float(-0.0));

        // Integer uniforms have no such wrinkle: they dedupe exactly.
        assert_eq!(UniformType::Int(i32::MIN), UniformType::Int(i32::MIN));
        assert_ne!(UniformType::Int(0), UniformType::UnsignedInt(0));
    }

    #[test]
    fn uniform_type_matrix_transpose_flag_is_part_of_its_identity() {
        let m = [0.0f32; 4];
        assert_ne!(
            UniformType::Matrix2 {
                transpose: false,
                matrix: m
            },
            UniformType::Matrix2 {
                transpose: true,
                matrix: m
            },
        );
        // Same payload, different arity -> different uniforms.
        assert_ne!(
            UniformType::FloatVec2([1.0, 2.0]),
            UniformType::IntVec2([1, 2])
        );
    }

    #[test]
    fn uniform_create_preserves_empty_unicode_and_huge_names() {
        let huge = "n".repeat(100_000);
        for name in ["", "u_color", "\u{1F600}", "e\u{0301}", huge.as_str()] {
            let u = Uniform::create(name.to_string(), UniformType::Int(0));
            assert_eq!(u.uniform_name.as_str(), name);
        }
    }

    // GlShader error paths

    #[test]
    fn gl_shader_new_reports_no_shader_compiler_instead_of_panicking() {
        // Missing shader compiler (`GL_SHADER_COMPILER == GL_FALSE`) must return `Err` without panicking.
        let ctx = null_ctx();
        let huge = "x".repeat(200_000);
        for (vert, frag) in [
            ("", ""),
            ("   \t\n  ", "\n\n"),
            ("not glsl at all ;;;{{{", "\u{1F600}"),
            ("void main(){}", "void main(){}"),
            (huge.as_str(), huge.as_str()),
        ] {
            let err = GlShader::new(&ctx, vert, frag).unwrap_err();
            assert_eq!(err, GlShaderCreateError::NoShaderCompiler);
        }
    }

    #[test]
    fn shader_error_types_format_without_panicking_on_unicode_and_extremes() {
        let vert = VertexShaderCompileError {
            error_id: i32::MIN,
            info_log: AzString::from("\u{1F600} log".to_string()),
        };
        let frag = FragmentShaderCompileError {
            error_id: i32::MAX,
            info_log: AzString::from(String::new()),
        };
        let link = GlShaderLinkError {
            error_id: -1,
            info_log: AzString::from("multi\nline\0log".to_string()),
        };

        assert!(alloc::format!("{vert}").contains("-2147483648"));
        assert!(alloc::format!("{vert}").contains("\u{1F600}"));
        assert!(alloc::format!("{frag}").contains("2147483647"));

        let compile = GlShaderCompileError::Vertex(vert);
        assert!(alloc::format!("{compile}").contains("Failed to compile vertex shader"));
        // Debug delegates to Display -- must agree, and must not recurse.
        assert_eq!(alloc::format!("{compile:?}"), alloc::format!("{compile}"));

        let frag_err = GlShaderCompileError::Fragment(frag);
        assert!(alloc::format!("{frag_err}").contains("Failed to compile fragment shader"));

        let create = GlShaderCreateError::Link(link);
        assert!(alloc::format!("{create}").contains("Shader linking error"));
        assert_eq!(alloc::format!("{create:?}"), alloc::format!("{create}"));
        assert!(alloc::format!("{}", GlShaderCreateError::NoShaderCompiler)
            .contains("doesn't include a shader compiler"));
    }

    // Texture getters, refcounting, and degenerate-driver paths

    #[test]
    fn texture_descriptor_mirrors_the_texture_including_extreme_sizes() {
        let tex = test_texture(42, 640, 480);
        let d = tex.get_descriptor();
        assert_eq!(d.width, 640);
        assert_eq!(d.height, 480);
        assert_eq!(d.format, RawImageFormat::RGBA8);
        assert_eq!(d.offset, 0);
        assert!(!d.flags.is_opaque);
        assert!(!d.flags.allow_mipmaps, "textures map 1:1, never mipmapped");

        // Zero-size and u32::MAX-size must not panic or wrap in the descriptor.
        let zero = test_texture(1, 0, 0);
        assert_eq!(zero.get_descriptor().width, 0);
        assert_eq!(zero.get_descriptor().height, 0);

        let huge = test_texture(1, u32::MAX, u32::MAX);
        assert_eq!(huge.get_descriptor().width, u32::MAX as usize);
        assert_eq!(huge.get_descriptor().height, u32::MAX as usize);

        // is_opaque must be carried through from the flags, not hardcoded.
        let opaque = Texture::create(
            7,
            TextureFlags {
                is_opaque: true,
                is_video_texture: true,
            },
            PhysicalSizeU32 {
                width: 2,
                height: 2,
            },
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            null_ctx(),
            RawImageFormat::BGRA8,
        );
        assert!(opaque.get_descriptor().flags.is_opaque);
        assert_eq!(opaque.get_descriptor().format, RawImageFormat::BGRA8);
    }

    #[test]
    fn texture_clone_and_drop_share_one_refcount_without_double_freeing() {
        // Texture is refcounted through a raw Box<AtomicUsize>; a miscount here
        // is a double-free (or a leaked GL texture). Exercise fan-out + drop.
        let tex = test_texture(9, 4, 4);
        let clones: Vec<Texture> = (0..16).map(|_| tex.clone()).collect();
        for c in &clones {
            assert_eq!(c.texture_id, 9);
            assert_eq!(c.size, tex.size);
            assert_eq!(c.format, tex.format);
            assert!(c.run_destructor);
        }
        // Equality/Hash are by texture id.
        assert_eq!(clones[0], tex);
        assert_eq!(clones[0], clones[1]);
        assert_ne!(tex, test_texture(10, 4, 4));

        drop(clones); // 16 drops...
        drop(tex); // ...then the last one actually frees.
    }

    #[test]
    fn texture_display_and_debug_render_id_and_size() {
        let tex = test_texture(3, 16, 32);
        assert_eq!(alloc::format!("{tex}"), "Texture { id: 3, 16x32 }");
        // Debug delegates to Display.
        assert_eq!(alloc::format!("{tex:?}"), alloc::format!("{tex}"));
    }

    #[test]
    fn texture_paint_stroke_is_a_noop_when_gl_is_unusable() {
        // Documented: "No-op if the GL context is unusable". With no brush shader
        // (program id 0) this must bail out before touching GL -- including for
        // NaN / infinite / negative radii and coordinates, which must not produce
        // a huge dab loop. (`!(radius > 0.0)` is written that way precisely so it
        // also rejects NaN.)
        let mut tex = test_texture(5, 8, 8);
        assert_eq!(tex.gl_context.get_brush_shader(), 0);

        for radius in [1.0, 0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX] {
            let mut brush = Brush::new(
                ColorU {
                    r: 255,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                radius,
            );
            brush.hardness = f32::NAN;
            brush.flow = f32::INFINITY;
            brush.spacing = 0.0; // would be a divide-by-zero step without the .max(0.01)
            tex.paint_stroke(f32::NAN, f32::NEG_INFINITY, f32::MAX, -0.0, brush);
            tex.paint_dot(f32::NAN, f32::NAN, brush);
        }

        // A zero-sized texture is the other early-out (tw/th <= 0).
        let mut zero = test_texture(6, 0, 0);
        zero.paint_dot(
            0.0,
            0.0,
            Brush::new(
                ColorU {
                    r: 1,
                    g: 1,
                    b: 1,
                    a: 1,
                },
                4.0,
            ),
        );
    }

    #[test]
    fn texture_copy_to_raw_image_returns_a_null_image_on_every_degenerate_input() {
        // `w <= 0 || h <= 0` guards `u32 -> i32` conversion for `glReadPixels` so widths >= 2^31
        // do not sign-extend negatively inside `gl-context-loader`.
        let is_null_image = |img: &RawImage| img.width == 0 && img.height == 0;

        // texture id 0 -> null image
        assert!(is_null_image(&test_texture(0, 16, 16).copy_to_raw_image()));
        // zero size -> null image
        assert!(is_null_image(&test_texture(1, 0, 0).copy_to_raw_image()));
        assert!(is_null_image(&test_texture(1, 16, 0).copy_to_raw_image()));
        assert!(is_null_image(&test_texture(1, 0, 16).copy_to_raw_image()));

        // `u32::MAX` and `2^31` cast to negative `i32` and must be caught by the guard.
        assert!(is_null_image(
            &test_texture(1, u32::MAX, u32::MAX).copy_to_raw_image()
        ));
        assert!(is_null_image(
            &test_texture(1, 1 << 31, 1 << 31).copy_to_raw_image()
        ));

        // Valid id + valid size, but the driver hands back no framebuffer
        // (`fbo == 0`) -> still a clean null image, no unwrap panic.
        assert!(is_null_image(&test_texture(1, 4, 4).copy_to_raw_image()));
    }

    #[test]
    #[should_panic(expected = "called `Option::unwrap()` on a `None` value")]
    fn texture_clear_panics_when_the_driver_allocates_no_framebuffer() {
        // Documented panic when `gen_framebuffers` returns an empty list (unlike `paint_stroke`
        // and `copy_to_raw_image`, which degrade gracefully).
        test_texture(1, 4, 4).clear();
    }

    // VertexArrayObject / VertexBuffer

    #[test]
    fn vertex_array_object_clone_and_drop_share_one_refcount() {
        let layout = VertexLayout {
            fields: VertexAttributeVec::from_const_slice(&[]),
        };
        let vao = VertexArrayObject::new(layout, 77, null_ctx());
        assert_eq!(vao.vao_id, 77);
        assert!(vao.run_destructor);

        let clones: Vec<VertexArrayObject> = (0..8).map(|_| vao.clone()).collect();
        assert!(clones.iter().all(|c| c.vao_id == 77));
        assert_eq!(clones[0], vao);
        drop(clones);
        drop(vao);
    }

    #[test]
    fn vertex_buffer_new_raw_keeps_its_fields_and_refcounts_its_clones() {
        let vao = VertexArrayObject::new(
            VertexLayout {
                fields: VertexAttributeVec::from_const_slice(&[]),
            },
            1,
            null_ctx(),
        );
        let vb = VertexBuffer::new_raw(11, 300, vao, 22, 40, IndexBufferFormat::TriangleStrip);

        assert_eq!(vb.vertex_buffer_id, 11);
        assert_eq!(vb.vertex_buffer_len, 300);
        assert_eq!(vb.index_buffer_id, 22);
        assert_eq!(vb.index_buffer_len, 40);
        assert_eq!(vb.index_buffer_format, IndexBufferFormat::TriangleStrip);
        assert_eq!(
            alloc::format!("{vb}"),
            "VertexBuffer { buffer: 11 (length: 300) }"
        );

        // Eq/Hash are by vertex_buffer_id.
        let clones: Vec<VertexBuffer> = (0..8).map(|_| vb.clone()).collect();
        assert_eq!(clones[0], vb);
        drop(clones);
        drop(vb);

        // A zero-length buffer is degenerate but legal.
        let empty_vao = VertexArrayObject::new(
            VertexLayout {
                fields: VertexAttributeVec::from_const_slice(&[]),
            },
            0,
            null_ctx(),
        );
        let empty = VertexBuffer::new_raw(0, 0, empty_vao, 0, 0, IndexBufferFormat::Points);
        assert_eq!(empty.vertex_buffer_len, 0);
    }

    #[allow(dead_code)] // the field only exists to give the vertex a realistic size/layout
    struct TestVertex {
        _xy: [f32; 2],
    }

    impl VertexLayoutDescription for TestVertex {
        fn get_description() -> VertexLayout {
            VertexLayout {
                fields: vec![VertexAttribute {
                    va_name: AzString::from_const_str("vAttrXY"),
                    layout_location: OptionUsize::None,
                    attribute_type: VertexAttributeType::Float,
                    item_count: 2,
                }]
                .into(),
            }
        }
    }

    #[test]
    #[should_panic(expected = "called `Option::unwrap()` on a `None` value")]
    fn vertex_buffer_new_panics_when_the_driver_allocates_no_vao() {
        // Documented panic when GL fails to allocate VAO/VBO IDs.
        let verts = [TestVertex { _xy: [0.0, 0.0] }];
        let _ = VertexBuffer::new(
            null_ctx(),
            0,
            &verts[..],
            &[0u32],
            IndexBufferFormat::Triangles,
        );
    }
}

#[cfg(test)]
mod gl_state_restore_tests {
    //! Verifies texture helpers restore pre-existing texture and framebuffer bindings via
    //! `*_BINDING` queries (avoiding `GL_TEXTURE_2D`, which errors in core profiles).

    use core::cell::RefCell;

    use super::*;

    std::thread_local! {
        /// What this fake driver answers to glGetIntegerv, by name.
        static BOUND: RefCell<Vec<(u32, i32)>> = const { RefCell::new(Vec::new()) };
        /// Every glBindTexture / glBindFramebuffer / glBindRenderbuffer call:
        /// (which, target, name), `which` 0 / 1 / 2.
        static BINDS: RefCell<Vec<(u8, u32, u32)>> = const { RefCell::new(Vec::new()) };
    }

    extern "system" fn get_integer(name: u32, out: *mut i32) {
        let value = BOUND.with(|b| {
            b.borrow()
                .iter()
                .find(|(n, _)| *n == name)
                .map_or(0, |(_, v)| *v)
        });
        // SAFETY: the loader passes a buffer of at least one GLint.
        unsafe { *out = value };
    }

    extern "system" fn bind_texture(target: u32, name: u32) {
        BINDS.with(|b| b.borrow_mut().push((0, target, name)));
    }

    extern "system" fn bind_framebuffer(target: u32, name: u32) {
        BINDS.with(|b| b.borrow_mut().push((1, target, name)));
    }

    extern "system" fn bind_renderbuffer(target: u32, name: u32) {
        BINDS.with(|b| b.borrow_mut().push((2, target, name)));
    }

    extern "system" fn gen_names(n: i32, out: *mut u32) {
        for i in 0..n.max(0) {
            // SAFETY: the loader passes a buffer of `n` GLuints.
            unsafe { *out.add(i as usize) = 500 + i as u32 };
        }
    }

    /// A no-op driver that remembers the binds and answers the bindings
    /// `bound` names.
    fn recording(bound: Vec<(u32, i32)>) -> GlContextPtr {
        BOUND.with(|b| *b.borrow_mut() = bound);
        BINDS.with(|b| b.borrow_mut().clear());
        // SAFETY: every field is a function pointer, null is valid for each.
        let mut gl: GenericGlContext = unsafe { core::mem::zeroed() };
        gl.glGetIntegerv = get_integer as extern "system" fn(u32, *mut i32) as *const () as *mut c_void;
        gl.glBindTexture = bind_texture as extern "system" fn(u32, u32) as *const () as *mut c_void;
        gl.glBindFramebuffer = bind_framebuffer as extern "system" fn(u32, u32) as *const () as *mut c_void;
        gl.glBindRenderbuffer = bind_renderbuffer as extern "system" fn(u32, u32) as *const () as *mut c_void;
        let gen = gen_names as extern "system" fn(i32, *mut u32) as *const () as *mut c_void;
        gl.glGenTextures = gen;
        gl.glGenFramebuffers = gen;
        gl.glGenRenderbuffers = gen;
        GlContextPtr::new(RendererType::Software, Rc::new(gl))
    }

    /// The last bind of kind `which` (0 texture, 1 framebuffer, 2
    /// renderbuffer): its target and name.
    fn last_bind(which: u8) -> Option<(u32, u32)> {
        BINDS.with(|b| {
            b.borrow()
                .iter()
                .rev()
                .find(|(w, _, _)| *w == which)
                .map(|(_, target, name)| (*target, *name))
        })
    }

    #[test]
    fn a_texture_allocated_while_another_is_bound_leaves_that_one_bound() {
        let gl = recording(vec![(gl::TEXTURE_BINDING_2D, 77)]);
        let texture = Texture::allocate_rgba8(
            gl,
            PhysicalSizeU32 { width: 4, height: 4 },
            ColorU::TRANSPARENT,
        );
        assert_eq!(texture.texture_id, 500, "harness: the texture is the driver's");
        assert_eq!(
            last_bind(0),
            Some((gl::TEXTURE_2D, 77)),
            "the texture bound before the allocation is bound again"
        );
    }

    #[test]
    fn a_cleared_texture_leaves_the_bindings_it_found() {
        let gl = recording(vec![
            (gl::TEXTURE_BINDING_2D, 77),
            (gl::FRAMEBUFFER_BINDING, 9),
            (gl::RENDERBUFFER_BINDING, 4),
        ]);
        let mut texture = test_texture_on(gl, 12);
        texture.clear();
        assert_eq!(last_bind(0), Some((gl::TEXTURE_2D, 77)), "the texture it found");
        assert_eq!(last_bind(1), Some((gl::FRAMEBUFFER, 9)), "the framebuffer it found");
        assert_eq!(last_bind(2), Some((gl::RENDERBUFFER, 4)), "the renderbuffer it found");
    }

    fn test_texture_on(gl: GlContextPtr, texture_id: GLuint) -> Texture {
        Texture::create(
            texture_id,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 {
                width: 4,
                height: 4,
            },
            ColorU::TRANSPARENT,
            gl,
            RawImageFormat::RGBA8,
        )
    }
}

#[cfg(test)]
mod paint_stroke_state_tests {
    //! Verifies brush strokes preserve GL state, bind their own VAO attributes, and composite
    //! premultiplied alpha against a mock GL driver.

    use core::cell::RefCell;

    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Gl {
        framebuffer: u32,
        vertex_array: u32,
        program: u32,
        array_buffer: u32,
        element_buffer: u32,
        renderbuffer: u32,
        texture: u32,
        viewport: [i32; 4],
        blend: bool,
        scissor: bool,
        blend_func: [u32; 4],
        /// The vertex array that was bound at each `glVertexAttribPointer`.
        attribs_set_on: Vec<u32>,
        /// What was set at each `glDrawArrays`: (the blend function, the scissor test, the vertex array).
        drawn_with: Vec<([u32; 4], bool, u32)>,
        /// The vertices of each dab (pos.x, pos.y, uv.x, uv.y per corner).
        dabs: Vec<[f32; 16]>,
        next_name: u32,
    }

    /// What the renderer had: a framebuffer, vertex array and program of its own, the whole window as the
    /// viewport, a scissor on, no blending.
    fn renderers() -> Gl {
        Gl {
            framebuffer: 9,
            vertex_array: 5,
            program: 33,
            array_buffer: 12,
            element_buffer: 13,
            renderbuffer: 4,
            texture: 77,
            viewport: [0, 0, 2560, 1490],
            blend: false,
            scissor: true,
            blend_func: [gl::ONE, gl::ONE_MINUS_SRC_ALPHA, gl::ONE, gl::ONE_MINUS_SRC_ALPHA],
            attribs_set_on: Vec::new(),
            drawn_with: Vec::new(),
            dabs: Vec::new(),
            next_name: 100,
        }
    }

    std::thread_local! {
        static GL: RefCell<Gl> = RefCell::new(renderers());
    }

    fn with<R>(f: impl FnOnce(&mut Gl) -> R) -> R {
        GL.with(|g| f(&mut g.borrow_mut()))
    }

    extern "system" fn get_integer(name: u32, out: *mut i32) {
        with(|g| {
            let v: &[i32] = &match name {
                gl::FRAMEBUFFER_BINDING => [g.framebuffer as i32, 0, 0, 0],
                gl::VERTEX_ARRAY_BINDING => [g.vertex_array as i32, 0, 0, 0],
                gl::CURRENT_PROGRAM => [g.program as i32, 0, 0, 0],
                gl::ARRAY_BUFFER_BINDING => [g.array_buffer as i32, 0, 0, 0],
                gl::ELEMENT_ARRAY_BUFFER_BINDING => [g.element_buffer as i32, 0, 0, 0],
                gl::RENDERBUFFER_BINDING => [g.renderbuffer as i32, 0, 0, 0],
                gl::TEXTURE_BINDING_2D => [g.texture as i32, 0, 0, 0],
                gl::VIEWPORT => g.viewport,
                gl::BLEND_SRC_RGB => [g.blend_func[0] as i32, 0, 0, 0],
                gl::BLEND_DST_RGB => [g.blend_func[1] as i32, 0, 0, 0],
                gl::BLEND_SRC_ALPHA => [g.blend_func[2] as i32, 0, 0, 0],
                gl::BLEND_DST_ALPHA => [g.blend_func[3] as i32, 0, 0, 0],
                _ => [0; 4],
            };
            let n = if name == gl::VIEWPORT { 4 } else { 1 };
            for (i, x) in v.iter().take(n).enumerate() {
                // SAFETY: the loader passes a buffer of the size the query names.
                unsafe { *out.add(i) = *x };
            }
        });
    }

    extern "system" fn get_boolean(name: u32, out: *mut u8) {
        let on = with(|g| match name {
            gl::BLEND => g.blend,
            gl::SCISSOR_TEST => g.scissor,
            _ => false,
        });
        // SAFETY: the loader passes a buffer of one GLboolean.
        unsafe { *out = u8::from(on) };
    }

    extern "system" fn gen_names(n: i32, out: *mut u32) {
        with(|g| {
            for i in 0..n.max(0) {
                g.next_name += 1;
                // SAFETY: the loader passes a buffer of `n` GLuints.
                unsafe { *out.add(i as usize) = g.next_name };
            }
        });
    }

    extern "system" fn bind_framebuffer(_target: u32, name: u32) {
        with(|g| g.framebuffer = name);
    }
    extern "system" fn bind_vertex_array(name: u32) {
        with(|g| g.vertex_array = name);
    }
    extern "system" fn bind_texture(_target: u32, name: u32) {
        with(|g| g.texture = name);
    }
    extern "system" fn bind_renderbuffer(_target: u32, name: u32) {
        with(|g| g.renderbuffer = name);
    }
    extern "system" fn bind_buffer(target: u32, name: u32) {
        with(|g| {
            if target == gl::ELEMENT_ARRAY_BUFFER {
                g.element_buffer = name;
            } else {
                g.array_buffer = name;
            }
        });
    }
    extern "system" fn use_program(name: u32) {
        with(|g| g.program = name);
    }
    extern "system" fn viewport(x: i32, y: i32, w: i32, h: i32) {
        with(|g| g.viewport = [x, y, w, h]);
    }
    extern "system" fn enable(cap: u32) {
        with(|g| match cap {
            gl::BLEND => g.blend = true,
            gl::SCISSOR_TEST => g.scissor = true,
            _ => {}
        });
    }
    extern "system" fn disable(cap: u32) {
        with(|g| match cap {
            gl::BLEND => g.blend = false,
            gl::SCISSOR_TEST => g.scissor = false,
            _ => {}
        });
    }
    extern "system" fn blend_func(src: u32, dst: u32) {
        with(|g| g.blend_func = [src, dst, src, dst]);
    }
    extern "system" fn blend_func_separate(src_rgb: u32, dst_rgb: u32, src_a: u32, dst_a: u32) {
        with(|g| g.blend_func = [src_rgb, dst_rgb, src_a, dst_a]);
    }
    extern "system" fn vertex_attrib_pointer(_i: u32, _n: i32, _t: u32, _norm: u8, _stride: i32, _p: *const c_void) {
        with(|g| {
            let vao = g.vertex_array;
            g.attribs_set_on.push(vao);
        });
    }
    extern "system" fn draw_arrays(_mode: u32, _first: i32, _count: i32) {
        with(|g| {
            let seen = (g.blend_func, g.scissor, g.vertex_array);
            g.drawn_with.push(seen);
        });
    }
    extern "system" fn uniform_location(_program: u32, _name: *const i8) -> i32 {
        1
    }
    extern "system" fn nothing_u32(_a: u32) {}
    extern "system" fn nothing_u32_u32(_a: u32, _b: u32) {}
    extern "system" fn nothing_names(_n: i32, _names: *const u32) {}
    extern "system" fn nothing_texture(_a: u32, _b: u32, _c: u32, _d: u32, _e: i32) {}
    extern "system" fn nothing_uniform4(_l: i32, _a: f32, _b: f32, _c: f32, _d: f32) {}
    extern "system" fn nothing_uniform1(_l: i32, _a: f32) {}
    extern "system" fn nothing_pixel_store(_name: u32, _value: i32) {}
    extern "system" fn nothing_data(_t: u32, size: isize, p: *const c_void, _u: u32) {
        if size == 64 && !p.is_null() {
            let mut dab = [0.0_f32; 16];
            // SAFETY: the stroke hands over the 16 floats of a dab, 64 bytes.
            dab.copy_from_slice(unsafe { core::slice::from_raw_parts(p.cast::<f32>(), 16) });
            with(|g| g.dabs.push(dab));
        }
    }
    /// A framebuffer whose rows are numbered: row `i` of `h` is filled with the byte `i + 1`.
    extern "system" fn read_pixels(_x: i32, _y: i32, w: i32, h: i32, _f: u32, _t: u32, out: *mut c_void) {
        let out = out.cast::<u8>();
        for row in 0..h.max(0) as usize {
            for byte in 0..(w.max(0) as usize) * 4 {
                // SAFETY: the loader passes a buffer of w * h * 4 bytes.
                unsafe { *out.add(row * (w as usize) * 4 + byte) = (row + 1) as u8 };
            }
        }
    }

    fn driver() -> GenericGlContext {
        // SAFETY: every field is a function pointer, null is valid for each.
        let mut gl: GenericGlContext = unsafe { core::mem::zeroed() };
        macro_rules! set {
            ($field:ident, $f:expr, $ty:ty) => {
                gl.$field = ($f as $ty) as *const () as *mut c_void;
            };
        }
        set!(glGetIntegerv, get_integer, extern "system" fn(u32, *mut i32));
        set!(glGetBooleanv, get_boolean, extern "system" fn(u32, *mut u8));
        set!(glGenFramebuffers, gen_names, extern "system" fn(i32, *mut u32));
        set!(glGenBuffers, gen_names, extern "system" fn(i32, *mut u32));
        set!(glGenVertexArrays, gen_names, extern "system" fn(i32, *mut u32));
        set!(glBindFramebuffer, bind_framebuffer, extern "system" fn(u32, u32));
        set!(glBindVertexArray, bind_vertex_array, extern "system" fn(u32));
        set!(glBindTexture, bind_texture, extern "system" fn(u32, u32));
        set!(glBindRenderbuffer, bind_renderbuffer, extern "system" fn(u32, u32));
        set!(glBindBuffer, bind_buffer, extern "system" fn(u32, u32));
        set!(glUseProgram, use_program, extern "system" fn(u32));
        set!(glViewport, viewport, extern "system" fn(i32, i32, i32, i32));
        set!(glEnable, enable, extern "system" fn(u32));
        set!(glDisable, disable, extern "system" fn(u32));
        set!(glBlendFunc, blend_func, extern "system" fn(u32, u32));
        set!(glBlendFuncSeparate, blend_func_separate, extern "system" fn(u32, u32, u32, u32));
        set!(glVertexAttribPointer, vertex_attrib_pointer, extern "system" fn(u32, i32, u32, u8, i32, *const c_void));
        set!(glDrawArrays, draw_arrays, extern "system" fn(u32, i32, i32));
        set!(glGetUniformLocation, uniform_location, extern "system" fn(u32, *const i8) -> i32);
        set!(glEnableVertexAttribArray, nothing_u32, extern "system" fn(u32));
        set!(glDisableVertexAttribArray, nothing_u32, extern "system" fn(u32));
        set!(glDeleteProgram, nothing_u32, extern "system" fn(u32));
        set!(glDeleteBuffers, nothing_names, extern "system" fn(i32, *const u32));
        set!(glDeleteFramebuffers, nothing_names, extern "system" fn(i32, *const u32));
        set!(glDeleteVertexArrays, nothing_names, extern "system" fn(i32, *const u32));
        set!(glFramebufferTexture2D, nothing_texture, extern "system" fn(u32, u32, u32, u32, i32));
        set!(glUniform4f, nothing_uniform4, extern "system" fn(i32, f32, f32, f32, f32));
        set!(glUniform1f, nothing_uniform1, extern "system" fn(i32, f32));
        set!(glBufferData, nothing_data, extern "system" fn(u32, isize, *const c_void, u32));
        set!(glPixelStorei, nothing_pixel_store, extern "system" fn(u32, i32));
        set!(glReadPixels, read_pixels, extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void));
        gl
    }

    /// Mock GL context with brush shader program 77 (without shader compilation).
    fn painting_context() -> GlContextPtr {
        GlContextPtr {
            ptr: ManuallyDrop::new(Box::new(Rc::new(GlContextPtrInner {
                ptr: Rc::new(driver()),
                svg_shader: 0,
                svg_multicolor_shader: 0,
                fxaa_shader: 0,
                brush_shader: 77,
                glsl_version: AzString::from_const_str("150"),
                discarded: DiscardedGlObjects::new(),
            }))),
            renderer_type: RendererType::Hardware,
            run_destructor: true,
        }
    }

    /// One stroke of a soft brush on a 64 x 32 texture, on a driver in the renderer's state.
    fn one_stroke() -> Gl {
        with(|g| *g = renderers());
        let mut texture = Texture::create(
            21,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 { width: 64, height: 32 },
            ColorU::TRANSPARENT,
            painting_context(),
            RawImageFormat::RGBA8,
        );
        let mut brush = Brush::new(ColorU { r: 200, g: 20, b: 20, a: 255 }, 4.0);
        brush.flow = 0.5;
        texture.paint_stroke(8.0, 16.0, 40.0, 16.0, brush);
        with(|g| g.clone())
    }

    #[test]
    fn a_stroke_leaves_the_bindings_the_viewport_and_the_switches_as_the_renderer_had_them() {
        let after = one_stroke();
        let before = renderers();
        assert_eq!(after.framebuffer, before.framebuffer, "the framebuffer");
        assert_eq!(after.vertex_array, before.vertex_array, "the vertex array");
        assert_eq!(after.program, before.program, "the program");
        assert_eq!(after.array_buffer, before.array_buffer, "the array buffer");
        assert_eq!(after.element_buffer, before.element_buffer, "the element buffer");
        assert_eq!(after.renderbuffer, before.renderbuffer, "the renderbuffer");
        assert_eq!(after.texture, before.texture, "the texture");
        assert_eq!(after.viewport, before.viewport, "the viewport");
        assert_eq!(after.blend, before.blend, "blending");
        assert_eq!(after.scissor, before.scissor, "the scissor test");
        assert_eq!(after.blend_func, before.blend_func, "the blend function");
    }

    #[test]
    fn a_stroke_sets_its_attribute_arrays_on_a_vertex_array_of_its_own() {
        let after = one_stroke();
        let renderers_vao = renderers().vertex_array;
        assert!(!after.attribs_set_on.is_empty(), "the stroke set attribute pointers");
        assert!(
            after.attribs_set_on.iter().all(|vao| *vao != 0 && *vao != renderers_vao),
            "the renderer's vertex array is not changed, and a core profile needs one: {:?}",
            after.attribs_set_on
        );
    }

    #[test]
    fn a_stroke_draws_with_the_scissor_off_and_the_premultiplied_blend() {
        let after = one_stroke();
        assert!(!after.drawn_with.is_empty(), "the stroke drew its dabs");
        for (func, scissor, _vao) in &after.drawn_with {
            assert!(!scissor, "a scissor left on would cut the dabs to its rectangle");
            assert_eq!(
                *func,
                [gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA, gl::ONE, gl::ONE_MINUS_SRC_ALPHA],
                "the colour times the dab's alpha, the alpha 'over'"
            );
        }
    }

    /// A stroke of a soft brush (radius 4, a dab every pixel) on a 64 x 32 texture from (`x0`, `y0`) to (`x1`, `y1`), on a
    /// driver in the renderer's state: what the driver was asked to do.
    fn stroke_from(x0: f32, y0: f32, x1: f32, y1: f32) -> Gl {
        with(|g| *g = renderers());
        let mut texture = Texture::create(
            21,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 { width: 64, height: 32 },
            ColorU::TRANSPARENT,
            painting_context(),
            RawImageFormat::RGBA8,
        );
        texture.paint_stroke(x0, y0, x1, y1, Brush::new(ColorU { r: 200, g: 20, b: 20, a: 255 }, 4.0));
        with(|g| g.clone())
    }

    /// Off-texture brush strokes emit zero dabs and issue no GL buffer uploads or draw calls.
    #[test]
    fn a_stroke_off_the_texture_draws_nothing_and_sets_nothing_up() {
        for (x0, y0, x1, y1) in [
            (5000.0, 10.0, 11000.0, 10.0),
            (-11000.0, 10.0, -5000.0, 10.0),
            (10.0, -11000.0, 20.0, -5000.0),
            (10.0, 5000.0, 20.0, 11000.0),
            // a dot off the texture, as `paint_dot` makes it: a stroke of no length
            (5000.0, 10.0, 5000.0, 10.0),
            (-500.0, 10.0, -500.0, 10.0),
            (10.0, 500.0, 10.0, 500.0),
        ] {
            let after = stroke_from(x0, y0, x1, y1);
            assert!(after.dabs.is_empty(), "({x0}, {y0}) -> ({x1}, {y1}): {} dabs drawn", after.dabs.len());
            assert!(after.drawn_with.is_empty(), "no draw call");
            assert!(after.attribs_set_on.is_empty(), "no vertex array was set up for nothing");
            assert_eq!(after.next_name, renderers().next_name, "no object was made");
        }
    }

    /// A stroke that crosses the texture draws the dabs whose box reaches it (the radius is 4 and a dab comes every
    /// pixel: the 64 columns and four on each side), not the 6,001 along its whole length.
    #[test]
    fn a_stroke_that_crosses_the_texture_draws_the_dabs_in_view() {
        let after = stroke_from(-3000.0, 16.0, 3000.0, 16.0);
        assert!((64..=80).contains(&after.dabs.len()), "{} dabs drawn", after.dabs.len());
        let xs = |d: &[f32; 16]| (d[0], d[4]);
        for dab in &after.dabs {
            let (left, right) = xs(dab);
            assert!(right > -1.0 && left < 1.0, "a dab off the texture was drawn: NDC x {left} .. {right}");
        }
    }

    /// In-bounds brush strokes emit all dabs, and sub-step strokes emit a single dab.
    #[test]
    fn a_stroke_on_the_texture_draws_every_dab_of_it() {
        // 32 px at a step of 1 px: 33 dabs, as before.
        assert_eq!(one_stroke().dabs.len(), 33);
        assert_eq!(stroke_from(20.0, 10.0, 20.0, 10.0).dabs.len(), 1);
        assert_eq!(stroke_from(20.0, 10.0, 20.4, 10.0).dabs.len(), 1);
        // A stroke that starts off the texture and ends on it draws the dabs from where its box first reaches it.
        let enters = stroke_from(-40.0, 16.0, 30.0, 16.0);
        assert!((34..=40).contains(&enters.dabs.len()), "{} dabs", enters.dabs.len());
    }

    /// Brush strokes with NaN or infinite endpoints emit zero dabs.
    #[test]
    fn a_stroke_that_is_not_finite_draws_nothing() {
        for (x0, y0, x1, y1) in [
            (0.0, 0.0, f32::INFINITY, 0.0),
            (f32::NAN, 0.0, 10.0, 10.0),
            (0.0, 0.0, 10.0, f32::NEG_INFINITY),
        ] {
            let after = stroke_from(x0, y0, x1, y1);
            assert!(after.dabs.is_empty() && after.drawn_with.is_empty(), "({x0}, {y0}) -> ({x1}, {y1})");
        }
    }

    /// Single dab of a soft brush centered at texture row `y` of a 64x32 texture.
    fn dab_at(y: f32) -> [f32; 16] {
        with(|g| *g = renderers());
        let mut texture = Texture::create(
            21,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 { width: 64, height: 32 },
            ColorU::TRANSPARENT,
            painting_context(),
            RawImageFormat::RGBA8,
        );
        texture.paint_dot(20.0, y, Brush::new(ColorU { r: 9, g: 9, b: 9, a: 255 }, 2.0));
        with(|g| g.dabs.first().copied().expect("a dab was drawn"))
    }

    #[test]
    fn a_dab_near_the_top_of_a_texture_lands_in_the_first_rows_of_its_memory() {
        // The compositor shows row 0 of a texture at the top of its box, as the SVG shader writes it: a
        // stroke at the top of the picture must be painted in the first rows, not the last.
        let (top, bottom) = (dab_at(3.0), dab_at(29.0));
        let ys = |d: &[f32; 16]| [d[1], d[5], d[9], d[13]];
        assert!(ys(&top).iter().all(|y| *y < -0.5), "NDC y of a dab 3 rows from the top of 32: {:?}", ys(&top));
        assert!(ys(&bottom).iter().all(|y| *y > 0.5), "and 3 rows from the bottom: {:?}", ys(&bottom));
    }

    #[test]
    fn the_corners_of_a_dab_run_counter_clockwise_so_a_culling_renderer_keeps_them() {
        let d = dab_at(10.0);
        let p = |i: usize| (d[i * 4], d[i * 4 + 1]);
        let area = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        assert!(area(p(0), p(1), p(2)) > 0.0, "the first triangle of the strip");
        assert!(area(p(1), p(3), p(2)) > 0.0, "and the second (the strip alternates)");
    }

    #[test]
    fn reading_a_texture_back_keeps_the_order_of_its_rows_and_the_framebuffer_binding() {
        with(|g| *g = renderers());
        let texture = Texture::create(
            21,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 { width: 2, height: 3 },
            ColorU::TRANSPARENT,
            painting_context(),
            RawImageFormat::RGBA8,
        );
        let image = texture.copy_to_raw_image();
        let RawImageData::U8(bytes) = &image.pixels else {
            panic!("8-bit pixels");
        };
        let first_bytes_of_rows: Vec<u8> = (0..3).map(|row| bytes.as_ref()[row * 8]).collect();
        assert_eq!(first_bytes_of_rows, vec![1, 2, 3], "row 0 stays row 0: the memory is top-down");
        assert_eq!(with(|g| g.framebuffer), 9, "the renderer's framebuffer is bound again");
    }
}

mod discarded_object_tests {
    //! A handle never deletes its GL object itself: the context that is current when the last
    //! handle goes may be another window's, where the same number is another object.

    use core::cell::RefCell;

    use super::*;

    std::thread_local! {
        /// Every name a delete call named, whichever context it was made through.
        static DELETED: RefCell<Vec<GlObject>> = const { RefCell::new(Vec::new()) };
    }

    fn note(names: *const u32, n: i32, object: fn(GLuint) -> GlObject) {
        for i in 0..n.max(0) as usize {
            // SAFETY: the loader passes `n` names.
            let name = unsafe { *names.add(i) };
            DELETED.with(|d| d.borrow_mut().push(object(name)));
        }
    }

    extern "system" fn delete_textures(n: i32, names: *const u32) {
        note(names, n, GlObject::Texture);
    }
    extern "system" fn delete_vertex_arrays(n: i32, names: *const u32) {
        note(names, n, GlObject::VertexArray);
    }
    extern "system" fn delete_buffers(n: i32, names: *const u32) {
        note(names, n, GlObject::Buffer);
    }
    extern "system" fn delete_program(name: u32) {
        DELETED.with(|d| d.borrow_mut().push(GlObject::Program(name)));
    }

    extern "system" fn gen_textures(n: i32, out: *mut u32) {
        for i in 0..n.max(0) as usize {
            // SAFETY: the loader passes room for `n` names.
            unsafe { *out.add(i) = 900 + i as u32 };
        }
    }

    fn window() -> GlContextPtr {
        // SAFETY: every field is a function pointer, null is valid for each.
        let mut gl: GenericGlContext = unsafe { core::mem::zeroed() };
        type Names = extern "system" fn(i32, *const u32);
        gl.glGenTextures = gen_textures as extern "system" fn(i32, *mut u32) as *const () as *mut c_void;
        gl.glDeleteTextures = delete_textures as Names as *const () as *mut c_void;
        gl.glDeleteVertexArrays = delete_vertex_arrays as Names as *const () as *mut c_void;
        gl.glDeleteBuffers = delete_buffers as Names as *const () as *mut c_void;
        gl.glDeleteProgram = delete_program as extern "system" fn(u32) as *const () as *mut c_void;
        GlContextPtr {
            ptr: ManuallyDrop::new(Box::new(Rc::new(GlContextPtrInner {
                ptr: Rc::new(gl),
                svg_shader: 1,
                svg_multicolor_shader: 2,
                fxaa_shader: 3,
                brush_shader: 4,
                glsl_version: AzString::from_const_str("150"),
                discarded: DiscardedGlObjects::new(),
            }))),
            renderer_type: RendererType::Hardware,
            run_destructor: true,
        }
    }

    fn texture(name: GLuint, of: &GlContextPtr) -> Texture {
        Texture::create(
            name,
            TextureFlags {
                is_opaque: false,
                is_video_texture: false,
            },
            PhysicalSizeU32 { width: 4, height: 4 },
            ColorU::TRANSPARENT,
            of.clone(),
            RawImageFormat::RGBA8,
        )
    }

    fn deleted() -> Vec<GlObject> {
        DELETED.with(|d| core::mem::take(&mut *d.borrow_mut()))
    }

    #[test]
    fn a_texture_is_deleted_in_its_own_context_and_never_by_its_last_handle() {
        let (one, other) = (window(), window());
        let of_one = texture(5, &one);
        let of_other = texture(5, &other);
        let _ = deleted();
        drop(of_one.clone());
        drop(of_one);
        assert_eq!(deleted(), Vec::new(), "whose texture 5 it would have been, nobody knows here");
        // The other window's frame: nothing of the first one is its business.
        other.delete_discarded();
        assert_eq!(deleted(), Vec::new());
        // The window's own frame.
        one.delete_discarded();
        assert_eq!(deleted(), vec![GlObject::Texture(5)]);
        one.delete_discarded();
        assert_eq!(deleted(), Vec::new(), "each once");
        drop(of_other);
    }

    #[test]
    fn the_buffers_and_the_vertex_array_of_a_vertex_buffer_wait_too() {
        let of = window();
        let layout = VertexLayout {
            fields: VertexAttributeVec::from_const_slice(&[]),
        };
        let buffer = VertexBuffer::new_raw(
            7,
            3,
            VertexArrayObject::new(layout, 8, of.clone()),
            0,
            0,
            IndexBufferFormat::Triangles,
        );
        let _ = deleted();
        drop(buffer);
        assert_eq!(deleted(), Vec::new());
        of.delete_discarded();
        let mut gone = deleted();
        gone.sort_by_key(|object| matches!(object, GlObject::VertexArray(_)));
        assert_eq!(gone, vec![GlObject::Buffer(7), GlObject::VertexArray(8)], "0 is no buffer");
    }

    #[test]
    fn a_closed_window_deletes_no_program_and_no_texture_of_the_window_that_is_current_now() {
        let closed = window();
        let last = texture(9, &closed);
        let _ = deleted();
        drop(closed);
        drop(last);
        assert_eq!(deleted(), Vec::new(), "they went with their context");
    }

    #[test]
    fn a_new_texture_makes_room_for_itself_first() {
        let of = window();
        drop(texture(5, &of));
        let _ = deleted();
        let _new = Texture::allocate_rgba8(
            of.clone(),
            PhysicalSizeU32 { width: 4, height: 4 },
            ColorU::TRANSPARENT,
        );
        assert_eq!(deleted(), vec![GlObject::Texture(5)], "an app that draws without a frame leaks nothing");
    }

    #[test]
    fn objects_put_down_from_many_threads_are_all_there_once() {
        let discarded = DiscardedGlObjects::new();
        std::thread::scope(|scope| {
            for thread in 0..4_u32 {
                let discarded = &discarded;
                scope.spawn(move || {
                    for i in 0..500 {
                        discarded.push(GlObject::Texture(thread * 1000 + i + 1));
                    }
                });
            }
        });
        let mut names: Vec<u32> = discarded
            .take()
            .into_iter()
            .map(|object| match object {
                GlObject::Texture(name)
                | GlObject::VertexArray(name)
                | GlObject::Buffer(name)
                | GlObject::Program(name) => name,
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 2000);
    }
}

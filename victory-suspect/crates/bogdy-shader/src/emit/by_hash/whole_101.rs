// The entries of `by_hash::WHOLE_101`: data only, read by the code there (which says what
// an entry means, and that the list is consulted only with `SUSPECT_WHOLE_WAVES_101` on); not
// part of the translator's identity (`crate::sources`): each program's cache key takes what
// applies to it (`crate::emit::rules_for`). Ported code: see NOTICE.md.
&[
    // Compute programs whose wave-wide values the two host waves gave each other through group
    // memory, behind a group barrier for each. As the console runs them, each thread carrying
    // two console lanes, a host wave is a whole console wave and gives those values itself. A
    // group of several console waves keeps its own group memory and barriers in that form only
    // with the switch on (`Shader::pair_lanes`); a program the pairing refuses keeps its other
    // forms.
    (0x0c02_8454_b585_43f0, Rule::LanePairs), // CS_ShadowUnifiedClearRaster
    (0x191e_caed_66ee_a3b1, Rule::LanePairs), // CS_ShadowRenderTiledCascades
    (0x2809_db6c_31de_483d, Rule::LanePairs), // CS_GenerateRayBinOffsets
    (0x2889_c213_28c6_9e58, Rule::LanePairs),
    (0x369c_be90_6ea7_2764, Rule::LanePairs), // CS_Visibility
    (0x5567_9a05_4764_9d0b, Rule::LanePairs), // CS_Tree_BatchCull
    (0x5dc3_b259_8662_2949, Rule::LanePairs), // CS_TV_Tiled
    (0x89d0_8e56_1897_d4e5, Rule::LanePairs), // CS_Tree_BatchCull_ImposterOnly
    (0x9d1d_228b_02e5_6a96, Rule::LanePairs), // CS_GenerateRayBinOffsets
    (0xa64f_464c_720e_baed, Rule::LanePairs),
    (0xa929_1095_52ce_1e84, Rule::LanePairs),
    (0xbad0_1f53_f532_48e5, Rule::LanePairs), // (in `IDLE_LDS_READS`)
    (0xe75a_b410_050a_e3e0, Rule::LanePairs), // CSVegetationPtFxOBBGpuSpawn
    (0xf0c9_1b4d_2578_f5bf, Rule::LanePairs),
    (0xfd46_5200_3220_8bed, Rule::LanePairs),
    // Compute programs whose console wave is their unit of work: the per-lane branches around
    // their cross-lane code taken by the whole wave, the two host waves exchanging there, and
    // the first-lane reads of values made of scalars alone made again from the scalars, with
    // no exchange.
    (0x926c_46ba_b3b8_6bd6, Rule::WaveWideMade),
    (0xc9da_71da_40af_2e28, Rule::WaveWideMade), // ptfx_CS_PreRenderSprite
    (0xdf3c_f10a_274e_26ca, Rule::WaveWideMade), // CS_Emit_Static_Cylinder
]

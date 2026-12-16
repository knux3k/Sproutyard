# 0593: Phone texture blocks (ASTC, ETC2) and phone quality presets

Date: 2026-12-16. Status: accepted. Package PLT-3. Focuses 3, 4.

## Decision

- `engine_assets::compress::Codec` is BC7, ASTC 4x4 (LDR) or ETC2 RGBA8: all 16-byte 4x4
  blocks, so mip sizes and the pack format are shared. ASTC is encoded with Arm's astcenc
  (`ctt-astcenc`, medium preset, alpha weighted), ETC2 with etcpak (`ctt-etcpak`); both build
  only off Android, behind the feature `phone-blocks`, which the `package` operations turn on.
  A phone build has no encoder: it reads the blocks its pack holds and otherwise draws plain
  RGBA8 textures.
- The renderer picks the codec from the device: BC7 when it has BC, else ASTC, else ETC2
  (`Renderer::set_block_codec` overrides). Packs store each as `bc7/`, `astc/`, `etc2/` keyed
  by the image hash. `Target::blocks` names the formats a target's pack keeps: `android`
  ASTC and ETC2, every other target BC7. `package_build` prepares only the formats its targets
  keep.
- Quality presets have a device class (`DeviceClass::HERE`, Phone on Android): the same names
  low, medium and high, phone versions with smaller shadow maps (512, 1024, 2048), one or two
  cascades, render scale 0.65 / 0.8 / 1.0, no ray tracing, LOD bias 2.0 / 1.5 / 1.25, and
  texture compression on unless the scene says otherwise.

## Rejected

- One phone format: ETC2 is on every GLES 3 and Vulkan phone but looks worse; ASTC is better
  and nearly universal on Vulkan phones but not on all. Both cost a quarter of RGBA8 in the
  pack, prepared once at build time.
- intel_tex_2's ASTC: its encoder is unimplemented in the published crate.
- Basis Universal (transcode at load): one file for all GPUs, but lower quality and a
  transcoder in the hot load path.

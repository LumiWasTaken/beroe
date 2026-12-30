# Architecture

Beroe is structured as a six-crate Cargo workspace separating domain types,
platform traits, Jellyfin protocol logic, OpenGL ES 2.0 UI rendering, and target-specific
window and media shells.

## Workspace Crates

| Crate | Role |
| --- | --- |
| `beroe-models` | `#![forbid(unsafe_code)]` domain types for server endpoints, QuickConnect and password auth, catalog items, `PlaybackPlan`, `UserSettings`, and `AppAction` / `CoreEvent` messages. |
| `beroe-backend` | `#![forbid(unsafe_code)]` traits (`VideoPlayerBackend`, `PlatformServices`), `RenderMode`, normalized `InputEvent` / `KeyCode` / `PointerIdleTracker` types, and codec/audio/HDR capability descriptors. |
| `beroe-core` | Non-blocking `CoreRuntime` driving `ureq` + `rustls` HTTPS calls, UDP port `7359` LAN discovery, QuickConnect polling, `DeviceProfile` generation, `/Sessions/Playing` heartbeats, `.srt`/`.vtt` parsing, and a two-worker image decode pool. |
| `beroe-ui` | `1920x1080` logical-canvas state machine (`UiApp`), spatial D-pad focus router, screen stack (`Onboarding`, `Home`, `Library`, `Search`, `Detail`, `Player`, `Settings`), and the OpenGL ES 2.0 / OpenGL 2.1+ renderer. |
| `beroe-desktop` | SDL2 shell for Linux, Windows, and macOS with keyboard, mouse, and `GameController` input translation plus runtime-loaded `libmpv` FBO playback. |
| `beroe-webos` | LG webOS shell (`armv7-unknown-linux-gnueabi`, EABI5 `softfp`, `glibc <= 2.31`) integrating SDL2 Wayland `wl_webos_foreign` punch-through, `libNDL_media.so.1`, Magic Remote scancodes, `libPmLogLib.so.3`, and `libluna-service2.so.3`. |

### Threading Model

The main thread owns the SDL2 window and OpenGL context and runs at vsync
(`60 Hz`) without blocking on network or disk I/O. On each frame, `CoreRuntime::step`
drains bounded `mpsc` channels from background HTTP workers, `10 s` playback progress
timers, and two artwork decode threads, forwarding `CoreEvent` and `PlayerEvent` batches
into `UiApp`.

## GLES 2.0 Batch, Text, and Texture Rendering

`beroe-ui` targets OpenGL ES 2.0 (`#version 100` shaders, adapted to `#version 120` on
desktop OpenGL 2.1/3.3 contexts) over a `1920x1080` logical canvas scaled to the physical
drawable viewport:

- **Quad Batching (`render/batch.rs`)**: `BatchRenderer` coalesces up to `4096` indexed
  quads (`16,384` vertices, `u16` indices) per draw call across two shader programs: an
  analytical SDF rounded-rectangle shader (solid/gradient fills, border strokes, focus
  rings, and drop shadows in a single pass) and a textured-quad shader. Nested clip regions
  translate logical rectangles into physical `glScissor` boxes.
- **Glyph Atlas (`render/text.rs`)**: `TextRenderer` rasterizes glyphs on demand via
  `fontdue` into a pre-allocated `1024x1024` single-channel texture (`GL_R8` when
  available, `GL_ALPHA` on pure GLES 2.0; `1 MiB` VRAM) using shelf packing. Host
  `Noto Sans` / `DejaVu Sans` font files (`<= 4 MiB`) are used when present, falling back
  to compiled-in `NotoSans-{Regular,Medium,Bold}.ttf` subsets. Full-atlas resets clear
  rows via a static `32 KiB` zero chunk over `glTexSubImage2D`.
- **Texture LRU (`render/textures.rs`)**: `TextureCache` enforces a `32 MiB` default VRAM
  budget on TV (`TV_TEXTURE_VRAM_BUDGET_BYTES`). Server image URLs bound dimensions at
  `maxWidth=360` WebP for cards and `maxWidth=1280` WebP for backdrops. Card images upload
  as `RGBA8`; opaque backdrops convert to `RGB565` (`GL_UNSIGNED_SHORT_5_6_5`) to halve
  VRAM. Uploads are capped at `2` textures per frame (`MAX_TEXTURE_UPLOADS_PER_FRAME`) to
  prevent frame-time spikes. Entering video playback evicts non-pinned UI textures down to
  a `4 MiB` floor (`PLAYBACK_TEXTURE_FLOOR_BYTES`) and shrinks the RAM bitmap cache to
  `4 MiB`.

## Video Output: `libNDL_media` Punch-Through vs `libmpv` FBO

`VideoPlayerBackend::render_mode()` selects between two composition paths:

### LG webOS (`RenderMode::HardwareOverlayPunchThrough`)

`beroe-webos` dlopens `libNDL_media.so.1` (`NdlPlayerBackend`), delegating HTTP range
streaming, HLS demuxing, hardware video decode (`VDEC`), and eARC audio passthrough to
webOS's out-of-process `/usr/sbin/starfish-media-pipeline` (`SMP`):

1. The SDL2 Wayland surface exports a `wl_webos_foreign` video region to obtain a
   compositor `windowId` (`appinfo.json` sets `"transparent": true`).
2. `NDL_MediaLoadWithOption` passes the stream URL, `Authorization` header, `windowId`,
   `mediaTransportType` (`"URI"` with a `32 MiB` buffer ceiling for Direct Play, `"HLS"`
   with a `24 MiB` ceiling for fMP4 transcodes), and initial `playTime.start`.
3. `SMP` outputs decoded frames onto the hardware `MAIN_SCALER` plane behind the Wayland
   surface.
4. During playback, `UiRenderer` clears the GLES2 framebuffer to `RGBA(0, 0, 0, 0)` over
   the video rectangle and composites the 60 fps OSD, Skip Intro prompt, and external
   subtitles directly above the hardware plane without extra GPU frame copies. Playback
   position is polled via `NDL_MediaGetCurrentPosition` at `4 Hz` (`250 ms`), and rapid
   D-pad scrub inputs are debounced before invoking `NDL_MediaSeekTo`.

### Desktop (`RenderMode::OpenGlFramebuffer`)

`beroe-desktop` dlopens `libmpv.so.2`, `libmpv-2.dll`, or `libmpv.2.dylib` at runtime
(`DesktopMpvBackend`):

1. Startup sets `LC_NUMERIC="C"` as required by `libmpv`. When `libmpv` is absent on the
   host, `DesktopVideoPlayer` degrades to `NullVideoPlayerBackend` so UI navigation and
   catalog browsing still function.
2. `mpv_render_context_create` binds to the SDL2 OpenGL context via `SDL_GL_GetProcAddress`
   with hardware decoding enabled (`hwdec=auto-safe`, `vo=libmpv`).
3. On atomic render-update wakeups, `mpv_render_context_render` draws the active video
   frame into FBO `0` at physical drawable dimensions (`flip_y = 1`), and `UiRenderer`
   draws the OSD over the same framebuffer without clearing color.

## Subtitle Handling

Subtitle delivery is negotiated per platform via Jellyfin `POST /Items/{id}/PlaybackInfo`:

- **External Plain Text (`srt`, `subrip`, `vtt`, `webvtt`)**: Declared `Method: "External"`
  on webOS (and used on desktop when external text tracks are selected).
  `beroe-core::subtitles` fetches the stream (`<= 2 MiB` limit), strips UTF-8 BOM and
  markup tags, builds a sorted cue table, and supplies active lines to `PlayerOsd` for
  GLES2 rendering while keeping video and audio in Direct Play.
- **Typeset and Bitmap Formats (`ass`, `ssa`, `pgssub`, `dvdsub`, `dvbsub`)**:
  - **webOS**: Declared `Method: "Encode"` by default (`BurnSubtitlesMode::Auto` /
    `AllComplexFormats`). Running client-side `libass` at 1080p on memory-constrained
    webOS 5+ (32-bit ARMv7 softfp, glibc 2.31) TVs causes swap thrashing and OOM
    terminations; using server-side hardware transcoding into fMP4 HLS preserves
    typesetting without client subtitle rasterization overhead.
    Switching audio or burned-in subtitle tracks mid-stream renegotiates `PlaybackInfo` at
    the current playback position, and stopping playback calls
    `DELETE /Videos/ActiveEncodings`.
  - **Desktop**: `libmpv` renders embedded `ass`/`ssa` and bitmap subtitle streams natively
    inside the OpenGL FBO pass (`sid` selection) without server transcoding unless burn-in
    is explicitly selected in settings.

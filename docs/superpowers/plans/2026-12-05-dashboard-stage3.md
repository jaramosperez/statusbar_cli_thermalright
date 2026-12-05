# Dashboard etapa 3: reproducción con portada — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** El bloque inferior del dashboard muestra lo que suena (Spotify, Amazon Music, YouTube en el navegador) con portada 82×82, título, artista, progreso y tiempo; sin reproducción, sigue el resumen HOY.

**Architecture:** Un recolector `media` lee las sesiones de los controles multimedia de Windows (WinRT `GlobalSystemMediaTransportControlsSessionManager`) detrás de un trait, para probar la lógica sin Windows Media. La lógica pura elige la sesión, mantiene la pausa 60 s y decodifica la portada solo cuando cambia la pista. El engine lo consulta en el hilo de telemetría, solo con `layout = dashboard`, y el renderer dibuja el bloque extrapolando la posición con `now`.

**Tech Stack:** Rust, crate `windows` 0.62 (features `Foundation`, `Media_Control`, `Storage_Streams`), `image`.

**Spec:** `docs/superpowers/specs/2026-12-05-dashboard-view-design.md` (sección "Bloque inferior", fuente "Música y video", etapa 3).

## Datos verificados en el PC del usuario (2026-12-05)

- `RequestAsync().join()` tarda ~11 ms; una sesión completa (propiedades + timeline + miniatura) ~7 ms.
- Edge reproduciendo: `SourceAppUserModelId` = `MSEdge`, `PlaybackStatus` = 4 (Playing), miniatura `image/png` de 26 KB.
- `Position` puede venir atrasada: hay que sumarle `now - LastUpdatedTime` mientras suena.
- Funciona sin inicializar COM a mano desde el hilo principal; en el hilo de telemetría hay que comprobarlo en la tarea 3.

## Global Constraints

- Solo en la vista `dashboard` y solo en Rust; la vista terminal y Python no cambian.
- "No se controla la reproducción de música; solo se muestra."
- Anti-objetivos: no subir CPU ni fps en reposo; que una fuente caída no congele ni rompa el panel.
- Título y artista no se escriben en logs. `/api/state` puede incluirlos (servidor local), nunca la imagen.
- Bloque inferior entre y=376 y y=470; portada 82×82.
- "Pausado: se mantiene 60 s con ⏸, luego pasa a HOY." "Sin miniatura: un cuadro con el color de la app." "Título largo: se recorta con …".
- Mientras suena algo no se dibujan TOK, USD ni el gráfico de HOY.
- Commits con `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. El servicio de medios no está, WinRT da error o no hay sesiones: se muestra HOY, sin pánico ni bloqueos largos.
2. Miniatura ausente, corrupta, enorme o no cuadrada: cuadro de color, o recorte central al cuadrado.
3. Pausa: 60 s en pausa y luego HOY; si vuelve a sonar reaparece; al cambiar de pista no hereda la pausa ni la portada anterior.
4. Posición desconocida, mayor que la duración, o duración 0: sin barra o barra recortada al 100 %, nunca negativa.
5. Títulos largos, emoji o CJK: recorte con `…` dentro del ancho, sin pisar la portada ni el borde.

---

### Task 1: Recolector de medios

**Files:**
- Modify: `Cargo.toml` (dependencia `windows`), `src/models.rs`, `src/collectors/mod.rs`
- Create: `src/collectors/media.rs` (lógica pura, tests y lector WinRT)

**Interfaces:**
- Produces, en `src/models.rs`:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum PlaybackState { Playing, Paused }

  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct NowPlaying {
      pub app: String,              // etiqueta: "Spotify", "Amazon Music", "Edge", "Chrome", …
      pub title: String,
      pub artist: Option<String>,
      pub state: PlaybackState,
      pub position_sec: Option<f64>, // en sampled_at
      pub duration_sec: Option<f64>,
      pub sampled_at: DateTime<Utc>,
      #[serde(skip)]
      pub cover: Option<Arc<RgbImage>>, // ya en 82×82
  }
  ```
- Produces, en `src/collectors/media.rs`:
  - `pub struct MediaSession { pub app_id: String, pub playing: bool, pub paused: bool, pub title: String, pub artist: Option<String>, pub position_sec: Option<f64>, pub duration_sec: Option<f64>, pub updated_at: Option<DateTime<Utc>> }`
  - `pub trait MediaSource: Send { fn sessions(&mut self) -> Result<Vec<MediaSession>, String>; fn cover(&mut self, app_id: &str, title: &str) -> Option<Vec<u8>>; }`
  - `pub fn app_label(app_id: &str) -> String`
  - `pub fn decode_cover(bytes: &[u8]) -> Option<RgbImage>` (recorte central cuadrado, 82×82, filtro Triangle)
  - `pub const COVER_PX: u32 = 82; pub const PAUSE_HOLD_SEC: i64 = 60;`
  - `pub struct MediaCollector` con `pub fn new(source: Box<dyn MediaSource>) -> Self`, `pub fn poll(&mut self, now: DateTime<Utc>) -> Option<NowPlaying>`, e `impl Default` con el lector WinRT.
  - `pub type MediaPoll = Box<dyn FnMut() -> Option<NowPlaying> + Send>;`

Reglas:
- Se ignoran las sesiones con título vacío.
- Gana la sesión que suena; si hay varias, la de `updated_at` más reciente.
- Si ninguna suena: la última pista mostrada (misma app y título) sigue en `Paused` hasta 60 s desde la última vez que se vio sonando; después, `None`.
- `position_sec` mientras suena: `position + (now - updated_at)`, entre 0 y la duración. Duración 0 o desconocida: `duration_sec = None`.
- La portada se pide y decodifica solo cuando cambia (app, título); los errores se guardan como "sin portada" para esa pista.
- `app_label`: contiene `Spotify` → `Spotify`; `AmazonMusic` o `Amazon Music` → `Amazon Music`; `MSEdge` → `Edge`; `chrome` → `Chrome`; `firefox` → `Firefox`; si no, el último segmento de la ruta, sin `.exe` y sin lo que sigue a `!`.
- `sessions()` con `Err`: `None`, y el error se registra una vez por cambio, sin títulos.

- [ ] **Step 1: Write the failing tests** (en `media.rs`, con una `FakeSource` que guarda las sesiones y cuenta las llamadas a `cover`)

```rust
#[test] fn playing_session_wins_and_position_advances()
// dos sesiones: Edge en pausa y Spotify sonando (position 30, updated_at now-5s, duration 200)
// poll(now) → app "Spotify", state Playing, position_sec Some(35.0), duration_sec Some(200.0)

#[test] fn pause_is_held_60s_then_dropped()
// suena en t0; en pausa en t0+30 → Some(Paused); en t0+61 → None; vuelve a sonar en t0+62 → Some(Playing)

#[test] fn cover_is_decoded_once_per_track()
// tres polls de la misma pista → cover pedida 1 vez, Some con 82×82; nueva pista → 2 veces

#[test] fn broken_cover_and_empty_titles()
// cover bytes "garbage" → cover None, pista igual se muestra; sesión con title "" → None

#[test] fn position_is_clamped()
// position 500, duration 200 → 200.0; duration 0 → duration_sec None; updated_at en el futuro → no resta

#[test] fn source_error_is_none()

#[test] fn non_square_cover_is_center_cropped()
// PNG 200×100 con mitad izquierda roja y derecha azul → 82×82; píxel (41,41) es mezcla del centro, no del borde

#[test] fn app_labels()
// "Spotify.exe" → "Spotify", "AmazonMobileLLC.AmazonMusic_kc6t79cpj4tp0!AmazonMobileLLC.AmazonMusic" → "Amazon Music",
// "MSEdge" → "Edge", "C:\\Program Files\\Foo\\Bar.exe" → "Bar"
```

- [ ] **Step 2: Run and watch fail** — `cargo test --lib media` → no compila (faltan tipos).
- [ ] **Step 3: Implement** modelos, lógica y `WinMediaSource` (guarda el manager; `GetSessions`, `GetPlaybackInfo().PlaybackStatus()` 4 = Playing y 5 = Paused, `TryGetMediaPropertiesAsync().join()`, `GetTimelineProperties()`; `TimeSpan` en unidades de 100 ns; `LastUpdatedTime.UniversalTime` en 100 ns desde 1601-01-01; miniatura con `OpenReadAsync` + `DataReader`, rechazando más de 4 MB).
- [ ] **Step 4: Run** — `cargo test --lib media` → PASS; `cargo clippy --all-targets -- -D warnings` limpio.
- [ ] **Step 5: Commit** — `feat: now-playing collector from Windows media sessions`

### Task 2: Bloque "sonando" en el dashboard

**Files:**
- Modify: `src/renderer/dashboard.rs`, `src/renderer/mod.rs`, `examples/render_scenarios.rs` (campo `now_playing`, sin portada)
- Test: `tests/dashboard.rs`

**Interfaces:**
- Consumes: `NowPlaying`, `PlaybackState` (tarea 1).
- Produces: `render_with_apps(&self, tools, telemetry, apps, media: Option<&NowPlaying>, profile, anim_tick, now)` y `render_dashboard_at(..., apps, media, profile, anim_tick, now)`. `render_at` pasa `None`.

Disposición (y entre 376 y 470):
- Divisor en y=376. Portada en (12, 384), 82×82; sin portada, cuadro del color de la app.
- x=106: línea 1 (y≈388), app en su color, 13 px; a la derecha, "en pausa" en `muted` con un ícono de pausa de dos rectángulos (si está en pausa).
- Línea 2 (y≈404): título, 17 px negrita, `text`, recortado hasta `RIGHT`.
- Línea 3 (y≈426): artista, 14 px, `muted`, recortado; se omite si es `None`.
- Línea 4 (y≈448): barra de progreso con `draw_tinted_bar` (alto 8) entre x=106 y x=370, y `m:ss / m:ss` alineado a `RIGHT`. Sin duración: sin barra; solo la posición, si se conoce.
- Mientras suena, la posición es `position_sec + (now - sampled_at)`, recortada a la duración; en pausa queda fija.
- Colores: Spotify `bar_green`, Amazon Music `cyan_label`, el resto `coral`.
- Con `media` presente no se dibuja HOY.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn now_playing_replaces_today()
// con media Playing: el área 376–470 no tiene el verde de "HOY" en (12..60, 386..400); el píxel (50, 420) es de la portada (color fijo de la imagen de prueba)

#[test] fn missing_cover_draws_app_colored_square()
// cover None, app "Spotify" → píxel (53, 425) == DARK_CLI.bar_green

#[test] fn progress_extrapolates_while_playing_and_freezes_when_paused()
// position 60, duration 120, sampled_at now-30s: Playing → hay relleno en x=106+0.70*264 y no en x=106+0.80*264; Paused → relleno hasta ~50 %

#[test] fn long_title_stays_inside()
// título de 200 caracteres con emoji y CJK → no hay píxeles de texto en x > RIGHT dentro de y 400..422, ni en x < 106

#[test] fn no_media_still_shows_today()
// media None → igual a la imagen de la etapa 2 (comparar con render_with_apps sin media)
```

- [ ] **Step 2: Run and watch fail** — `cargo test --test dashboard` → no compila (firma nueva).
- [ ] **Step 3: Implement** `draw_now_playing(img, fonts, media, now, pal)` y `format_clock(sec: f64) -> String` (`m:ss`, o `h:mm:ss` desde una hora).
- [ ] **Step 4: Run** — `cargo test` → PASS; render del escenario con y sin portada (`cargo run --example render_scenarios -- sc.json out`) revisado a ojo, en tema oscuro y claro.
- [ ] **Step 5: Commit** — `feat: draw now playing with cover on the dashboard`

### Task 3: Engine y comprobación real

**Files:**
- Modify: `src/engine.rs`, `src/models.rs` (`StateSnapshot.now_playing`), `tests/server.rs`

**Interfaces:**
- Consumes: `MediaPoll`, `MediaCollector::default()` (tarea 1), `render_with_apps(..., media, ...)` (tarea 2).
- Produces: `EngineConfig.media: Option<MediaPoll>`; estado `now_playing: Option<NowPlaying>`; `StateSnapshot.now_playing` con `#[serde(default, skip_serializing_if = "Option::is_none")]` (la portada nunca se serializa).

Reglas:
- Se consulta en el hilo `poll-telemetry`, después de `ai_apps`, solo con `profile.layout == LayoutMode::Dashboard`; con otra vista, `now_playing = None`.
- La música no sube los fps: el reposo sigue en 1 fps.
- Un pánico del lector queda contenido como en `poll_ai_apps`.

- [ ] **Step 1: Write the failing test** en `tests/server.rs`: `now_playing_reaches_the_state_api_without_cover` — el harness usa `media: Some(...)`, que devuelve una pista con portada; tras `poll_collectors_once()` con layout dashboard, `state["now_playing"]["title"]` es la pista y no hay clave `cover`; con layout terminal, la clave no aparece.
- [ ] **Step 2: Run and watch fail** — `cargo test --test server` → no compila (`media` no existe).
- [ ] **Step 3: Implement** el cableado en el engine y el snapshot.
- [ ] **Step 4: Run** — `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `uv run pytest`, `uv run python scripts/render_parity.py --out <scratchpad>` → todo verde. Probar en el puerto 18481 con música sonando: `/api/state` trae `now_playing` y `/api/frame.png` muestra portada y progreso. Revisar que el CPU del proceso en reposo no suba.
- [ ] **Step 5: Commit** — `feat: poll now playing for the dashboard`. Preguntar antes de reinstalar en el panel y antes de subir.

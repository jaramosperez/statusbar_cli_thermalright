# Dashboard: nombres, GitHub y logos — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cabecera `WORKSTATION`, sección `LLM · CTX` con 2 apps, un bloque de contribuciones de GitHub en el espacio liberado, y un ícono del servicio en el reproductor.

**Architecture:** El recolector `github` ejecuta `gh api graphql` (sin ventana, con tiempo límite) cada 30 min en el hilo de telemetría y entrega un `GithubActivity` ya resumido. El renderer dibuja el calendario y los totales. Los íconos son mapas de bits propios en el código, elegidos por la etiqueta de la app.

**Tech Stack:** Rust, `std::process::Command` con `gh`, `serde_json`, `image`.

**Spec:** `docs/superpowers/specs/2026-12-05-dashboard-view-design.md` (sección "Nombres, GitHub y logos").

## Datos verificados (2026-12-05)

- `gh auth status`: sesión iniciada. La consulta `viewer.contributionsCollection.contributionCalendar` devuelve `totalContributions` (3036) y 53 semanas de `contributionDays{contributionCount contributionLevel date}`. `contributionLevel` es `NONE`, `FIRST_QUARTILE`, `SECOND_QUARTILE`, `THIRD_QUARTILE` o `FOURTH_QUARTILE`.
- Amazon Music en la web de Edge se informa como `MSEdge`. La etiqueta de la app instalada se verifica en la tarea 4.

## Global Constraints

- Solo la vista dashboard en Rust; la vista terminal y Python no cambian.
- No se guardan ni se registran tokens de GitHub. Se usa la sesión de `gh` y no se pide otra clave.
- GitHub se consulta cada 30 min como máximo. Una consulta fallida reintenta a los 5 min, no en cada ciclo.
- Sin `gh` o sin sesión, el bloque no aparece y nada se rompe.
- `gh` corre sin ventana (`CREATE_NO_WINDOW`) y con un tiempo límite de 10 s.
- Disposición entre y=175 y y=372: 2 filas LLM (y=196 y y=254), bloque GitHub desde y≈316.

## Review Focus

1. `gh` no instalado, sin sesión, sin red o con JSON inesperado: sin bloque y sin pánico; se reintenta a los 5 min.
2. `gh` colgado: se termina a los 10 s y no frena la telemetría más que eso, y solo cada 30 min.
3. Semana actual incompleta (menos de 7 días) o calendario con menos de 53 semanas: la grilla se alinea a la derecha y por día de la semana.
4. Racha: si hoy no hay contribuciones, se cuenta hasta ayer; si ayer tampoco hay, la racha es 0.
5. Nombre de app sin ícono conocido: nota musical, y el texto no se superpone con el ícono.

---

### Task 1: Nombres y 2 filas LLM

**Files:** Modify `src/renderer/dashboard.rs`; Test `tests/dashboard.rs`.

- [ ] **Step 1: Tests**
  - `rows_are_the_three_most_recent_within_a_day` pasa a `rows_are_the_two_most_recent_within_a_day`: con 4 candidatas recientes, `select_ai_rows` devuelve 2 (las más recientes).
  - Las pruebas de 3 filas (`three_rows_stay_inside_their_area`) quedan en 2 filas dentro de y < 316.
- [ ] **Step 2: Run** — `cargo test --test dashboard` → FAIL.
- [ ] **Step 3: Implement** — `pub const AI_ROWS: usize = 2;` y `take(AI_ROWS)`; textos `WORKSTATION` y `LLM · CTX`.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat: rename the dashboard header and LLM section, keep two rows`

### Task 2: Recolector de GitHub

**Files:** Create `src/collectors/github.rs`; Modify `src/models.rs`, `src/collectors/mod.rs`.

**Interfaces:**
- `models.rs`:
  ```rust
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct GithubActivity {
      pub total: u32,           // último año
      pub today: u32,
      pub streak_days: u32,
      pub levels: Vec<u8>,      // 0..=4 por día, del más antiguo al de hoy
      pub last_date: chrono::NaiveDate,
  }
  ```
- `github.rs`:
  - `pub fn parse_calendar(v: &Value) -> Option<GithubActivity>` (recibe el JSON completo de `gh api graphql`)
  - `pub fn streak(counts: &[u32]) -> u32`
  - `pub struct GithubCollector` con `pub fn new(fetch: GithubFetch) -> Self`, `pub fn poll(&mut self, now: Instant) -> Option<GithubActivity>` (cachea; consulta solo si pasaron 30 min, o 5 min tras un error), e `impl Default` que usa `gh`.
  - `pub type GithubFetch = Box<dyn FnMut() -> Result<Value, String> + Send>;`
  - `pub type GithubPoll = Box<dyn FnMut() -> Option<GithubActivity> + Send>;`

- [ ] **Step 1: Tests**
  - `parses_calendar`: un JSON con 2 semanas (la última de 3 días) da `total`, `levels.len() == 10`, niveles mapeados `NONE→0 … FOURTH_QUARTILE→4`, `today` igual al último conteo y `last_date` igual a la última fecha.
  - `streak_counts_back_from_today_or_yesterday`: `[1,0,2,3,4]` da 3; `[1,2,3,0]` da 3 (hoy aún sin contribuciones); `[1,0,0]` da 0; `[]` da 0.
  - `bad_json_is_none`: JSON sin `data`, o con `weeks` de otro tipo, da `None`.
  - `polls_every_30_min_and_retries_errors_after_5`: con un fetch falso que cuenta llamadas, una consulta correcta no se repite antes de 30 min; un error se reintenta a los 5 min; tras un error se conserva el último dato bueno.
- [ ] **Step 2: Run** — `cargo test --lib github` → no compila.
- [ ] **Step 3: Implement** — el fetch por defecto ejecuta `gh api graphql -f query=…` con `CREATE_NO_WINDOW` y lo termina si pasan 10 s (hilo que espera con `wait_timeout` casero: `try_wait` cada 50 ms y luego `kill`).
- [ ] **Step 4: Run** — PASS, y una prueba real con un ejemplo temporal que imprima solo `total`, `today`, `streak_days` y `levels.len()`.
- [ ] **Step 5: Commit** — `feat: GitHub contribution calendar collector via gh`

### Task 3: Bloque GitHub en el dashboard

**Files:** Modify `src/renderer/dashboard.rs`, `src/renderer/mod.rs` (parámetro `github: Option<&GithubActivity>`), `examples/render_scenarios.rs`; Test `tests/dashboard.rs`.

Disposición:
- Sección `GITHUB` en y=316, color `purple`.
- Grilla desde (12, 334): columnas = semanas (máx. 53, la actual a la derecha), filas = día de la semana (domingo arriba, como GitHub). Celda de 5 px con 1 px de separación.
- Colores: nivel 0 `bar_muted_dim`; niveles 1–4 `mix(bg, bar_green)` al 40, 60, 80 y 100 %.
- A la derecha (x ≥ 340): `3036 / año`, `hoy 6` y `racha 12d`, en 13 px.
- Sin datos: no se dibuja nada.

- [ ] **Step 1: Tests**
  - `github_grid_is_right_aligned_by_weekday`: con 10 días que terminan un jueves, la celda de hoy está en la última columna (x=12+52·6) y en la fila del jueves (y=334+4·6), con el color del nivel.
  - `github_block_stays_between_rows_and_bottom`: con datos llenos (371 días, todos nivel 4) no hay píxeles del bloque fuera de y 316..372 ni de x 12..468.
  - `no_github_no_block`: sin datos, la zona 316..372 queda con el color de fondo.
- [ ] **Step 2: Run** — FAIL (firma).
- [ ] **Step 3: Implement** `draw_github(img, fonts, gh, pal)`.
- [ ] **Step 4: Run** — PASS y revisión a ojo del escenario.
- [ ] **Step 5: Commit** — `feat: draw the GitHub contribution calendar on the dashboard`

### Task 4: Íconos del servicio y cableado

**Files:** Create `src/renderer/media_icons.rs`; Modify `src/renderer/dashboard.rs`, `src/renderer/mod.rs`, `src/collectors/media.rs` (`app_label` del PWA de Amazon Music verificado), `src/engine.rs`, `src/models.rs` (`StateSnapshot.github`), `tests/server.rs`.

- Íconos de 14×14 como mapas de texto (un carácter por píxel) para Spotify, Amazon Music, YouTube, Edge, Chrome, Firefox y la nota musical. `pub fn media_icon(app: &str) -> &'static Icon`. Van en (106, 385); el nombre de la app empieza en x=124.
- Engine: `EngineConfig.github: Option<GithubPoll>`, consultado en el hilo de telemetría después de media y solo con layout dashboard; estado `github`; `StateSnapshot.github` se omite si es `None`.

- [ ] **Step 1: Tests**
  - `each_service_has_its_icon`: `media_icon("Spotify")`, `"Amazon Music"`, `"YouTube"`, `"Edge"` y `"Chrome"` son distintos entre sí y del ícono genérico; `"Foo"` da el genérico.
  - `media_icon_sits_left_of_the_app_name`: en el render con Spotify hay píxeles verdes del ícono en x 106..120 y el nombre empieza en x ≥ 124.
  - `github_reaches_the_state_api`: en `tests/server.rs`, el harness con `github: Some(...)` y layout dashboard expone `state["github"]["total"]`.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement**. Con Amazon Music instalada como app por el usuario, leer su `SourceAppUserModelId` real y ajustar `app_label` con una prueba.
- [ ] **Step 4: Run** — `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `uv run pytest`, render parity; servidor en 18481 con datos reales (GitHub visible, ícono de la app que suena).
- [ ] **Step 5: Commit** — `feat: service icons and GitHub polling on the dashboard`. Preguntar antes de instalar en el panel y de subir.

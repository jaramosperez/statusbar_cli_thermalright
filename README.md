# Statusbar — Thermalright Grand Vision 360 AI Panel

Monitor local en Windows 10/11 para mostrar el uso de cuota, timers de reset, iconos de marca y puntitos animados de "pensando" para **Claude Code**, **Cursor** y **Antigravity** en la pantalla cuadrada de **480×480** del **Thermalright Grand Vision 360 ARGB WHITE**.

## Modos de salida

1. **TRCC-Coexistence Mode (por defecto, `trcc_coexist`)**:
   - Mantiene TRCC abierto (curvas de ventiladores, bomba y ARGB).
   - Levanta el **Control Studio** en `http://127.0.0.1:18480/` y una vista limpia 480×480 en `http://127.0.0.1:18480/canvas` (o ventana borderless `--preview-window`) lista para capturar con **TRCC Screen Cast**.
2. **Direct USB Mode (`direct_hardware`)**:
   - Reemplaza a TRCC enviando los frames 480×480 directo por USB Bulk al dispositivo `VID 0x87AD : PID 0x70DB`.
   - Requiere cerrar TRCC por completo (incluida la bandeja del sistema) y tener el driver `WinUSB` asociado a `87AD:70DB` (si Windows usa otro driver propietario, asigná `WinUSB` con **Zadig**).
   - Si TRCC está abierto o el dispositivo no está disponible, **cae automáticamente a modo preview/coexistencia** con un aviso claro en Control Studio sin crashear.

## Instalación y ejecución

```powershell
uv sync --dev
uv run statusbar
```

Luego abrí en tu navegador:
- **Control Studio (layouts, temas White/Dark, simulador, modo de salida):** `http://127.0.0.1:18480/`
- **Vista 480×480 para TRCC Screen Cast:** `http://127.0.0.1:18480/canvas`

Opciones útiles:
```powershell
uv run statusbar --preview-window          # Abre también la ventana 480x480 sin bordes
uv run statusbar --mode direct_hardware    # Arranca directo en modo USB (con TRCC cerrado)
uv run statusbar install-hooks             # Registra hooks no bloqueantes en Claude Code, Cursor y Antigravity
uv run statusbar uninstall-hooks           # Remueve los hooks
uv run statusbar diagnose                  # Diagnóstico de las 3 herramientas sin mostrar tokens
uv run statusbar test-usb                  # Prueba directa del panel Thermalright 87AD:70DB
```

### Binario nativo (Rust)

El mismo CLI existe como binario nativo, con los mismos comandos y opciones, y es compatible con `profile.json`, `state_cache.json` y `/api/*`. Para instalarlo para tu usuario (sin admin):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1
```

El script hace lo siguiente:
- Compila `statusbar.exe` (CLI y hooks) y `statusbarw.exe` (servidor sin ventana de consola) y los copia a `%LOCALAPPDATA%\Programs\statusbar`.
- Registra `statusbarw.exe` para que arranque al iniciar sesión.
- Respalda las configs de los IDEs (`*.statusbar-<fecha>.bak`).
- Ejecuta `install-hooks`. Los hooks quedan apuntando al binario y reemplazan los de Python.
- Arranca el servidor.

Para desinstalar, agregá `-Uninstall`; los hooks, el autostart y los binarios se quitan, y el perfil y los logs se conservan. Para compilarlo a mano: `cargo build --release`.

### Vista dashboard (solo binario Rust)

`--layout dashboard`, o el botón **Dashboard PC + IA** en Control Studio: CPU, GPU, RAM, VRAM, red, contexto de Claude Code y resumen del día. La versión Python dibuja la vista terminal en su lugar.

## Logs y diagnóstico

- Al servir, Statusbar escribe un log rotativo (1 MB × 3) en `%LOCALAPPDATA%\statusbar\logs\statusbar.log`.
- Cada herramienta loguea **solo cuando cambia de estado** (entra en error o se recupera), no en cada poll.
- Los tokens (Bearer, `token=`, `csrf=`, JWT, API keys) se enmascaran como `***` en logs y en `/api/health`.
- Control Studio muestra por herramienta el motivo del error (p. ej. `Session expired (401)`), la última actualización y la ruta del log.

```powershell
uv run statusbar --log-level DEBUG             # Más detalle (por defecto INFO)
uv run statusbar --log-file C:\ruta\mi.log     # Otra ubicación
uv run statusbar --no-log-file                 # Solo consola
```

## Verificación automática (sin hardware USB)

```powershell
uv run ruff check src tests
uv run pytest -v
```

Ver guía completa de validación en [specs/001-thermalright-ai-panel/quickstart.md](./specs/001-thermalright-ai-panel/quickstart.md).

## Licencia

MIT, ver [LICENSE](./LICENSE).

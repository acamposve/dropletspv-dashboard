# dropletspv-dashboard

Aplicación de escritorio nativa y liviana para Fedora, orientada a monitorear y administrar Droplets de DigitalOcean.

- **Stack:** Rust + GTK4/libadwaita, sin WebView ni runtime JavaScript.
- **Estado:** MVP funcional cerrado (PRs #1–#8); cierre documental en el PR #9. El detalle y lo diferido a v1.1 está en [`docs/MVP_CLOSURE.md`](docs/MVP_CLOSURE.md).
- **Normativa y diseño:** [`CONSTITUTION.md`](CONSTITUTION.md) y [`SPEC.md`](SPEC.md).

## 1. Requisitos en Fedora

Dependencias de compilación (instalación única en el host):

```bash
sudo dnf install rust cargo gcc gtk4-devel libadwaita-devel glib2-devel \
  pkgconf-pkg-config rustfmt clippy
```

- `gtk4-devel`, `libadwaita-devel` y `glib2-devel`: bindings y enlace de la UI.
- `pkgconf-pkg-config` y `gcc`: detección de bibliotecas y compilación de dependencias nativas.
- `rustfmt` y `clippy`: quality gate local.
- `rust`/`cargo`: Fedora 45 trae Rust 1.100.1; el workspace declara `rust-version = 1.89`.

No se requieren:

- `sqlite-devel`: SQLite se compila embebida con `rusqlite` (`bundled-sqlite`).
- `openssl-devel`: TLS usa `rustls` con `ring`.
- `libsecret-devel`/`dbus-devel`: Secret Service se implementa con D-Bus en Rust puro.

Para el llavero se necesita una sesión D-Bus con **Secret Service** activo y desbloqueado: en Fedora 45 puede ser `oo7-daemon` o GNOME Keyring, siempre que exponga `org.freedesktop.secrets`.

## 2. Compilar y ejecutar

```bash
cargo build --release -p dropletspv-dashboard
# binario: target/release/dropletspv-dashboard

cargo run --release -p dropletspv-dashboard
```

La primera ejecución muestra el onboarding del token. Los datos locales se guardan en:

- `$XDG_DATA_HOME/dropletspv-dashboard/state.db` si `XDG_DATA_HOME` está definido.
- `~/.local/share/dropletspv-dashboard/state.db` en caso contrario.

## 3. Tests y quality gate

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

El gate de CI ejecuta exactamente esos tres comandos en `.github/workflows/ci.yml` y el runner instala `libgtk-4-dev`, `libadwaita-1-dev` y `pkg-config` (Ubuntu). La prueba real de Secret Service está marcada con `#[ignore]` para que el runner no necesite D-Bus/llavero.

Ejecución manual de esa prueba (requiere llavero desbloqueado, crea y elimina un ítem único):

```bash
cargo test -p dropletspv-credentials --test secret_service_live -- --ignored
```

Si el host no tiene los headers de GTK, el gate puede ejecutarse en un contenedor rootless Fedora 45 sin tocar el sistema anfitrión. El CI de este repositorio usa Ubuntu con los paquetes `libgtk-4-dev`/`libadwaita-1-dev`.

## 4. Token de DigitalOcean

### 4.1 Scopes recomendados

La app no puede consultar los scopes del token (la API no los expone). El comportamiento previsto está en `SPEC.md` §1.3: si una escritura devuelve `403`, la UI deshabilita creación/eliminación hasta que se reemplace el token.

**Solo monitoreo:** el preset **Read Only** de DigitalOcean cubre todas las lecturas. Si se usan scopes personalizados, el conjunto mínimo es:

```text
droplet:read
monitoring:read
image:read
sizes:read
regions:read
ssh_key:read
tag:read
```

Para que funcionen además el historial de snapshots y el seguimiento de acciones, agregar:

```text
snapshot:read
actions:read
```

**Creación y eliminación:** usar **Full Access** o un token personalizado con los scopes de lectura anteriores más:

```text
droplet:create
droplet:delete
tag:create   # necesario si el formulario envía tags
```

No se requieren `droplet:update`, `tag:delete` ni scopes de otros recursos. Referencias oficiales: [scopes de API](https://docs.digitalocean.com/reference/api/scopes/) y [crear token](https://docs.digitalocean.com/reference/api/create-personal-access-token/).

### 4.2 Almacenamiento seguro

El token se guarda exclusivamente en **Secret Service** (`org.freedesktop.secrets`) mediante el crate `secret-service`, con:

- servicio: `dropletspv-dashboard`
- cuenta: `digitalocean-api-token`
- etiqueta: `DigitalOcean API token — dropletspv-dashboard`

No hay fallback a archivo, SQLite, variable de entorno ni texto plano. La app nunca muestra el valor guardado: la UI y las preferencias solo indican **Configurado** / **No configurado**, y permiten reemplazarlo o eliminarlo. En memoria se maneja con `secrecy`; los logs usan redacción centralizada y nunca deben incluir el token ni `Authorization`.

Si el llavero está bloqueado o no disponible, la app muestra el error y no continúa con un fallback.

## 5. Uso

### 5.1 Dashboard y modo `STALE`

La app carga primero la caché local y luego refresca en segundo plano. El banner **STALE** aparece cuando:

- se está mostrando la última caché;
- falló la lista, métricas o backups;
- alguna métrica está `Stale`;
- pasó el umbral `stale_after = max(2 × poll_interval, 120 s)` sin un refresco exitoso.

`STALE` nunca significa “saludable”: es un aviso de que los datos pueden estar viejos. `UNAVAILABLE` indica que no hay datos. El botón de refresco de la cabecera fuerza una actualización y la última actualización exitosa se muestra en el resumen superior. La caché SQLite sobrevive reinicios y no es la fuente de verdad.

### 5.2 Alertas con histéresis

Hay reglas configurables para CPU, memoria y disco. Los valores por defecto son:

| Métrica | Warning | Crítico | Release warning | Release crítico | Sostenido mínimo | Cooldown de limpieza |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CPU | 75 % | 90 % | 70 % | 85 % | 3 min | 5 min |
| Memoria | 80 % | 95 % | 75 % | 90 % | 3 min | 5 min |
| Disco | 80 % | 95 % | 75 % | 90 % | 3 min | 5 min |

- Una alerta se activa solo si el umbral se sostiene durante la ventana mínima.
- No se libera por un pico transitorio; hace falta bajar del umbral de recuperación y cumplir el cooldown.
- Las muestras `Stale` o `Unavailable` no limpian una alerta activa y reinician los temporizadores pendientes.
- La falta de telemetría es desconocida, nunca “saludable”.
- Cada alerta muestra métrica, nivel, valor, umbral, ventana, acción sugerida y timestamps.
- Las acciones sugeridas son informativas: ninguna alerta ejecuta una acción de costo o destructiva.

### 5.3 Creación de Droplets

El formulario usa catálogos (regiones, tamaños/precios, imágenes de distribución y SSH keys) con validez de 6 horas; los refresca al abrirse y ante vencimiento. Valida nombre, región, tamaño/precio, disponibilidad por región, imagen, al menos una SSH key, tags y duplicidad de nombre (solo advertencia).

Antes de enviar el `POST` se muestra un resumen con la configuración y el costo mensual estimado del plan, y se exige marcar la confirmación explícita. El costo no incluye backups, snapshots, transferencia ni impuestos. El envío se bloquea mientras hay una operación en curso.

Un resultado ambiguo de `POST` (red, timeout o 5xx) no se reintenta automáticamente: se consulta el estado real por nombre y se reconcilia. Si la respuesta es ambigua, la app pide intervención manual.

### 5.4 Eliminación de Droplets

- Vista previa con nombre, ID, IP, región, tamaño y costo.
- Primera confirmación: checkbox de irreversibilidad.
- Segunda confirmación: ingreso del nombre exacto; el botón permanece deshabilitado hasta que coincida exactamente.
- Antes del `DELETE` se relee el Droplet y se comparan ID, nombre, región, IPv4 y tamaño. Si cambió, se aborta y se actualiza la vista previa para una nueva confirmación.
- El `DELETE` se envía por ID, no por nombre.
- Un resultado ambiguo se reconcilia con `GET /v2/droplets/{id}`; no se reenvía sin una nueva acción explícita.

### 5.5 Preferencias

La ventana de preferencias permite configurar el token (estado, reemplazo, eliminación), intervalo de sondeo, gracia de backups, umbrales/releases, ventanas sostenidas y cooldowns de las tres alertas. Los valores se persisten en SQLite y se validan antes de aplicar.

## 6. Auditoría local

Las mutaciones se registran en la tabla `mutation_audit` de `state.db`, con fecha UTC, acción, ID/nombre del Droplet, resultado (`succeeded`, `failed`, `rejected`, `cancelled`) y detalle normalizado. No se guardan tokens, `Authorization`, cuerpos de request/response ni datos de SSH.

Para revisarla se puede usar el CLI `sqlite3` (opcional; la app no lo requiere):

```bash
sqlite3 ~/.local/share/dropletspv-dashboard/state.db \
  "select datetime(occurred_at, 'unixepoch') as utc, action, droplet_id,
          droplet_name, outcome, detail
   from mutation_audit
   order by occurred_at desc, id desc
   limit 20;"
```

Un visor de auditoría dentro de la app y una vista guiada de reconciliación quedan para v1.1.

## 7. Integración de escritorio en Fedora

El repositorio incluye la plantilla:

[`packaging/com.acamposve.DropletSpvDashboard.desktop`](packaging/com.acamposve.DropletSpvDashboard.desktop)

`StartupWMClass` coincide con el application ID `com.acamposve.DropletSpvDashboard` y el `Exec` espera el binario `dropletspv-dashboard` en el `PATH`. Para una instalación local:

```bash
mkdir -p ~/.local/bin ~/.local/share/applications
install -Dm755 target/release/dropletspv-dashboard ~/.local/bin/dropletspv-dashboard
install -Dm644 packaging/com.acamposve.DropletSpvDashboard.desktop \
  ~/.local/share/applications/
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

Si se prefiere no copiar el binario, editar el campo `Exec=` de la plantilla con la ruta absoluta a `target/release/dropletspv-dashboard` antes de instalar el `.desktop`. La plantilla usa el icono estándar `utilities-system-monitor`; un icono propio y AppStream quedan para v1.1. Estos comandos los ejecuta el usuario y no se ejecutaron en el sistema del host durante el PR.

## 8. CI

`.github/workflows/ci.yml` define el check `quality-gate`, disparado en `pull_request` hacia `main` y `workflow_dispatch`:

1. instala dependencias GTK de Ubuntu;
2. instala Rust estable con `rustfmt`/`clippy`;
3. restaura la caché de Cargo;
4. ejecuta `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test`.

La prueba de Secret Service real no forma parte de ese job; se ejecuta manualmente con `--ignored` en una sesión de escritorio.

## 9. Cierre del MVP y v1.1

El checklist de cierre contra `CONSTITUTION.md` y `SPEC.md`, con evidencia y pruebas, está en [`docs/MVP_CLOSURE.md`](docs/MVP_CLOSURE.md). Quedan explícitamente diferidos a v1.1:

- empaquetado RPM formal y Flatpak;
- icono propio y metadatos AppStream;
- visor de auditoría dentro de la app y reconciliación guiada;
- integración continua de UI con display/D-Bus reales;
- verificación MSRV en CI y `Dependency Review` cuando el Dependency graph esté habilitado;
- auditoría de accesibilidad y localización.

El MVP funcional (monitoreo, alertas, `STALE`, creación/eliminación, auditoría y reconciliación) está completo y pasa el gate.

## 10. Gobernanza

Todo cambio entra por Pull Request desde una rama de feature; nunca se hace push ni merge directo a `main`. El merge y la aprobación son manuales y exclusivos de `acamposve`. El agente no aprueba ni hace merge.

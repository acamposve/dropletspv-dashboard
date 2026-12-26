# SPEC — dropletspv-dashboard

- **Versión:** 1.0
- **Fecha:** 2026-12-26
- **Estado:** propuesto; requiere aprobación y merge de `acamposve`.
- **Base:** [`CONSTITUTION.md`](CONSTITUTION.md) v1.0.

> Este documento traduce la constitución a decisiones técnicas concretas: estructura del workspace, contratos de dominio, integración con DigitalOcean API v2, persistencia, flujo de UI y plan de PRs. No es una implementación; el código comienza después de que este SPEC sea aprobado y mergeado.

## 1. Objetivo, alcance y límites

### 1.1 Alcance del MVP

- Listado de Droplets de la cuenta con estado, región, plan, IP pública, tags y costo mensual estimado del plan.
- Consumo actual de CPU, memoria, disco y load average, con marcas de frescura (`Fresh` / `Stale` / `Unavailable`).
- Alertas visuales de saturación con umbrales configurables, histéresis y contexto completo.
- Estado y antigüedad de backups y snapshots.
- Visualización del costo mensual estimado por Droplet y total de la cuenta.
- Flujos de creación y eliminación de Droplets con las salvaguardas de la constitución.

### 1.2 Fuera de alcance del MVP

- Operaciones de ciclo de vida distintas de crear y eliminar (power on/off, reboot, resize, rebuild, evacuate, transfer).
- Crear o eliminar snapshots/backups, cambiar políticas de backup o instalar el agente de monitoreo.
- Gestión de volúmenes, firewalls, DNS, VPCs, load balancers, bases de datos, Kubernetes o imágenes personalizadas.
- Creación de Droplets GPU y edición de su detalle específico.
- Costos de backups, snapshots, transferencia, IPs reservadas, impuestos o cualquier concepto distinto al plan base del Droplet.
- Notificaciones remotas (email, Slack), telemetría remota o sincronización entre máquinas.
- Autenticación OAuth; el MVP usa un token personal de DigitalOcean guardado en el llavero del sistema operativo.
- Empaquetado RPM/Flatpak; se planifica después del MVP funcional.

### 1.3 Límites externos que el diseño debe asumir

1. **La API no expone los scopes del token.** La app no puede saber de antemano si el token es de solo lectura; las acciones de escritura se deshabilitan cuando una operación devuelve `403` por autorización. El monitoreo sigue funcionando con un token de lectura (`droplet:read`, `monitoring:read`, `image:read`, `sizes:read`, `regions:read`, `ssh_key:read`, `tag:read`). Para escribir se requieren `droplet:create`, `droplet:delete` y, si se envían tags, `tag:create`.
2. **Las métricas dependen del agente de monitoreo.** Si las series no existen, la API puede devolver una respuesta exitosa con `result` vacío; el resultado de dominio debe ser `Unavailable`, no `Fresh` ni saludable.
3. **Los nombres de Droplet no son un identificador único fiable.** La reconciliación de operaciones ambiguas no reintenta a ciegas y, si no puede resolver el estado, pide intervención manual.
4. **Límites de la API:** 5000 requests/hora y 250 requests/minuto. Los headers `ratelimit-limit`, `ratelimit-remaining` y `ratelimit-reset` son la fuente operativa; el cliente debe respetarlos además del backoff.
5. **La API omite Droplets GPU en `/v2/droplets` por defecto.** El cliente debe consultar también `type=gpus` para no ocultar recursos de la cuenta.

## 2. Workspace Cargo

### 2.1 Estructura propuesta

```text
dropletspv-dashboard/
├── Cargo.toml                 # workspace virtual, dependencias y lints compartidos
├── Cargo.lock                 # se versiona (aplicación binaria)
├── .gitignore
├── README.md
├── CONSTITUTION.md
├── SPEC.md
└── crates/
    ├── domain/                # modelos, validaciones, errores y puertos; sin I/O ni GTK
    ├── app/                   # casos de uso y modelos de vista
    ├── api_client/            # adaptador HTTP de DigitalOcean
    ├── metrics/               # normalización de series del Monitoring API
    ├── alerting/              # máquina de estados de alertas e histéresis
    ├── storage/               # SQLite, migraciones y caché
    ├── credentials/           # Secret Service / GNOME Keyring
    ├── observability/         # logging estructurado y redacción central
    ├── ui/                    # widgets GTK4/libadwaita; sin HTTP/SQL/keyring directo
    └── dashboard/             # binario y composition root
```

Los nombres de paquete llevan el prefijo `dropletspv-` (por ejemplo, `dropletspv-domain`), salvo el binario final `dropletspv-dashboard`. Los directorios usan el nombre de la capa para facilitar la navegación.

Crates de soporte añadidos a los solicitados:

- `app`: materializa los "casos de uso" exigidos por la constitución y evita que la UI orqueste puertos de infraestructura.
- `observability`: centraliza `tracing`, formato estructurado y redacción; el resto de crates no configura logging.
- `dashboard`: único composition root; es el que conoce e instancia todos los adaptadores. La UI y `app` no dependen de adaptadores concretos.

### 2.2 Responsabilidades y direcciones de dependencia

```text
dashboard ──► ui ──► app ──► domain
   │                 ├─► alerting ──► domain
   │                 └─► metrics ──► domain
   ├─► api_client ──► domain
   ├─► storage ─────► domain
   ├─► credentials ─► domain
   └─► observability
```

Reglas:

- `domain` no depende de `reqwest`, `sqlite`, `gtk4`, `tokio` ni del llavero.
- `app` depende de `domain`, `alerting` y `metrics`; declara puertos en `domain` y no conoce adaptadores concretos.
- `api_client`, `storage` y `credentials` implementan puertos de `domain`.
- `ui` depende de `app` y `domain`; no importa `api_client`, `storage`, `credentials`, `reqwest`, `rusqlite` ni `secret-service`. No ejecuta HTTP ni SQL.
- `dashboard` es el único que cablea adaptadores y ejecuta el runtime de Tokio.
- `alerting` y `metrics` son librerías puras, sin red, sin reloj global y sin UI; reciben el tiempo como parámetro.
- Ninguna capa de negocio depende de `gtk4`.

### 2.3 Stack y dependencias previstas

- **Rust:** edición 2024, toolchain estable de Fedora, sin nightly. Se fija `rust-version` mínimo en el PR de scaffolding.
- **Async/HTTP:** `tokio` (runtime multi-hilo para tareas de red y sondeo), `reqwest` con `rustls` y raíces nativas del sistema (sin OpenSSL), `serde`/`serde_json`, `async-trait` para los puertos asíncronos.
- **Tiempo/dinero:** `time` (`OffsetDateTime`, siempre UTC) y `rust_decimal::Decimal` para todos los importes. No se usa `f64` para acumular costos. Porcentajes de métricas pueden ser `f64` validados.
- **Errores:** `thiserror` en librerías; el binario puede usar `anyhow` solo en `main`/wiring. No se propagan strings de error sin categoría.
- **Persistencia:** `rusqlite` enlazando la SQLite del sistema; operaciones ejecutadas fuera del hilo principal.
- **Secretos:** crate `secret-service` sobre D-Bus Secret Service; `secrecy`/`zeroize` para el token en memoria.
- **Logging:** `tracing` + `tracing-subscriber` con formato estructurado (JSON o texto estructurado) a stderr/journald.
- **UI:** `gtk4`, `libadwaita`, `glib`; sin WebView, sin runtime JS y sin framework web.
- **Pruebas:** `wiremock` para simular HTTP, `tempfile` para SQLite temporal y dobles en memoria para secretos y reloj. No se usan tokens reales ni red en tests.
- **Lints:** `unsafe_code` prohibido en todos los crates propios; se documenta excepción solo si una necesidad de FFI lo exige.

### 2.4 Módulos internos previstos

- `domain`: `droplet.rs`, `metrics.rs`, `alerting.rs`, `commands.rs`, `errors.rs`, `ports.rs`, `validation.rs`.
- `app`: `refresh.rs`, `alerts.rs`, `create.rs`, `delete.rs`, `settings.rs`, `view_model.rs`, `scheduler.rs`.
- `api_client`: `client.rs`, `auth.rs`, `endpoints.rs`, `dto/`, `mapping/`, `pagination.rs`, `retry.rs`, `rate_limit.rs`, `error.rs`.
- `metrics`: `cpu.rs`, `memory.rs`, `disk.rs`, `load.rs`, `window.rs`.
- `alerting`: `engine.rs`, `rules.rs`, `suggestions.rs`.
- `storage`: `db.rs`, `migrations/0001_init.sql`, `repo/{droplets,metrics,backups,catalog,config,audit}.rs`.
- `credentials`: `secret_store.rs`, `keyring.rs`.
- `observability`: `logging.rs`, `redaction.rs`.
- `ui`: `window.rs`, `dashboard.rs`, `preferences.rs`, `widgets/{droplet_row,alert_badge,stale_banner}.rs`, `dialogs/{create,delete}.rs`.
- `dashboard`: `main.rs`, `wiring.rs`, `runtime.rs`.
- Fixtures de red: `crates/api_client/tests/fixtures/`.

## 3. Contratos de dominio

Todos los tipos siguientes son tipos de dominio; los DTO de DigitalOcean viven en `api_client` y se validan antes de convertirse. Los timestamps son `OffsetDateTime` en UTC y se serializan como ISO-8601. Los importes son `Decimal`; la UI los muestra con dos decimales.

### 3.1 `DropletSummary`

```rust
use rust_decimal::Decimal;
use std::net::Ipv4Addr;
use time::OffsetDateTime;

pub struct DropletId(pub u64);

pub enum DropletStatus {
    New,
    Active,
    Off,
    Archive,
    Unknown(String),
}

pub enum BackupStatus {
    Disabled,
    Pending,
    Current,
    Overdue,
    Unknown,
}

pub struct DropletSummary {
    pub id: DropletId,
    pub name: String,
    pub status: DropletStatus,
    pub region: String,
    pub size_slug: String,
    pub vcpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub ip_v4: Option<Ipv4Addr>,
    pub tags: Vec<String>,
    pub monthly_cost_usd: Decimal,
    pub backup_status: BackupStatus,
    pub last_backup_at: Option<OffsetDateTime>,
    pub last_snapshot_at: Option<OffsetDateTime>, // cubre el requisito de snapshots de la constitución
}
```

Reglas y semántica:

- `ip_v4` es la primera IPv4 pública (`networks.v4[]` con `type == "public"`); `None` si no existe.
- `monthly_cost_usd` es el precio mensual del plan (`size.price_monthly`) y **no incluye** backups, snapshots, transferencia, IPs reservadas ni impuestos. El total de la cuenta es la suma `Decimal` de este campo.
- `status` mapea `new`, `active`, `off`, `archive`; valores desconocidos se conservan en `Unknown(String)` para no romper la UI ante extensiones de la API.
- `backup_status` se calcula con la política de backups y la lista de backups (sección 3.3); `last_backup_at` es el `created_at` máximo de `/backups` y `last_snapshot_at` el `created_at` máximo de `/snapshots`. El campo `last_snapshot_at` es una adición al listado solicitado para cubrir "estado/antigüedad de backups/snapshots".
- `tags` se normaliza sin duplicados; los tags requieren `tag:read`.

### 3.2 `DropletMetricsSnapshot`

```rust
pub struct LoadAverage {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

pub enum Staleness {
    Fresh,
    Stale,
    Unavailable,
}

pub struct DropletMetricsSnapshot {
    pub cpu_percent: Option<f64>,
    pub memory_percent: Option<f64>,
    pub disk_percent: Option<f64>,
    pub load_avg: Option<LoadAverage>,
    pub fetched_at: OffsetDateTime,
    pub staleness: Staleness,
}
```

- Los campos son `Option` porque las series pueden faltar individualmente (por ejemplo, agente ausente o ventana incompleta); no se inventan valores.
- `staleness` es el estado de la observación completa: `Fresh` cuando la lectura actual fue exitosa y vigente; `Stale` cuando se sirve el último snapshot cacheado tras un fallo o por superar el TTL; `Unavailable` cuando no hay datos utilizables.
- `fetched_at` es el instante de la observación que originó el snapshot. En `Stale` conserva el instante original del último fetch exitoso; en `Unavailable` sin caché es el instante del intento fallido.
- `load_avg` se completa solo si están disponibles las tres series (`load_1`, `load_5`, `load_15`).
- El historial de métricas almacena observaciones `Fresh` con al menos un valor utilizable; los estados `Stale`/`Unavailable` no se persisten como datos nuevos.
- La UI no muestra verde/saludable cuando `staleness != Fresh`. `Stale` y `Unavailable` se muestran explícitamente.

### 3.3 Estado de backups y snapshots

Se consumen `GET /v2/droplets/{id}/backups`, `GET /v2/droplets/{id}/snapshots` y `GET /v2/droplets/{id}/backups/policy`.

- `last_backup_at` = máximo `created_at` de los backups; `last_snapshot_at` = máximo `created_at` de los snapshots (ambos `Option`, `None` si la lista está vacía).
- `BackupStatus`:
  - `Disabled`: la política devuelve `backup_enabled = false`.
  - `Pending`: backups habilitados, sin backups todavía, y el fin de `next_backup_window` más el margen de gracia no ha pasado.
  - `Current`: backups habilitados, existe al menos un backup y el fin de `next_backup_window` más el margen de gracia no ha pasado.
  - `Overdue`: backups habilitados y el fin de `next_backup_window` más el margen de gracia ya pasó.
  - `Unknown`: política no disponible, `next_backup_window` ausente cuando backups está habilitado, o error de lectura.
- El margen de gracia (`backup_grace`) es configurable; valor inicial propuesto: 6 horas.
- La lectura de backups/snapshots se refresca con menor frecuencia que las métricas (sección 7.2) y se invalida tras crear o eliminar un Droplet.

### 3.4 Alertas e histéresis

```rust
use time::Duration;

pub enum AlertMetric { Cpu, Memory, Disk }
pub enum AlertLevel { Ok, Warning, Critical }

pub struct AlertState {
    pub metric: AlertMetric,
    pub level: AlertLevel,
    pub current_value: Option<f64>,
    pub threshold: Option<f64>,
    pub window: Duration,
    pub active_since: Option<OffsetDateTime>,
    pub last_sample_at: Option<OffsetDateTime>,
    pub suggested_action: Option<String>,
}

pub struct AlertRule {
    pub metric: AlertMetric,
    pub warning_threshold: f64,
    pub critical_threshold: f64,
    pub warning_release_threshold: f64,
    pub critical_release_threshold: f64,
    pub min_sustained: Duration,
    pub clear_cooldown: Duration,
    pub suggested_action: String,
}
```

Reglas de la máquina de estados:

1. Solo las muestras `Fresh` producen transiciones. Una muestra `Stale`/`Unavailable` o ausente conserva el nivel activo, pero reinicia los temporizadores de entrada y de limpieza; nunca convierte una alerta en `Ok` por falta de datos.
2. `warning_threshold < critical_threshold`; `warning_release_threshold < warning_threshold`; `critical_release_threshold < critical_threshold`; `warning_release_threshold <= critical_release_threshold`; todos los umbrales están en `0..=100`.
3. Para entrar desde `Ok` se requiere que el valor esté en o por encima del umbral correspondiente de forma continua durante `min_sustained` (ventana mínima sostenida). Si se cumple la ventana de `Critical`, se entra directamente a `Critical`; en caso contrario, al cumplirse la de `Warning` se entra a `Warning`.
4. Desde `Warning`, se escala a `Critical` si el valor se mantiene en o por encima de `critical_threshold` durante `min_sustained`.
5. Para bajar de `Critical` a `Warning` se requiere que el valor esté en o por debajo de `critical_release_threshold` durante `clear_cooldown`. Si además está en o por debajo de `warning_release_threshold`, se limpia directamente a `Ok`.
6. Para pasar de `Warning` a `Ok` se requiere que el valor esté en o por debajo de `warning_release_threshold` durante `clear_cooldown`.
7. Cualquier ascenso por encima de un umbral de liberación reinicia el temporizador de limpieza. Cualquier descenso por debajo de un umbral de entrada reinicia el temporizador de entrada correspondiente. La histéresis existe para evitar parpadeo por picos transitorios.
8. `active_since` es el inicio del nivel de severidad actual; `threshold` es el umbral de entrada de ese nivel; `window` es `min_sustained`; `suggested_action` se deriva de la regla.
9. El motor es puro y determinista: recibe `(estado previo, muestra, now, regla)` y devuelve el nuevo estado. Al iniciar la app se reconstruye desde el historial de métricas disponible; si no hay historial, comienza en `Ok`. Al reproducir el historial, los huecos mayores a `stale_after` se tratan como muestras no frescas.

Umbrales iniciales propuestos (todos configurables y persistidos en SQLite):

| Métrica | Warning | Critical | Release Warning | Release Critical | Ventana | Cooldown |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CPU | 75 % | 90 % | 70 % | 85 % | 3 min | 5 min |
| Memoria | 80 % | 95 % | 75 % | 90 % | 3 min | 5 min |
| Disco | 80 % | 95 % | 75 % | 90 % | 3 min | 5 min |

Acciones sugeridas informativas (nunca ejecutan acciones por sí solas):

- CPU: revisar procesos y considerar redimensionar el Droplet o distribuir la carga.
- Memoria: revisar consumo, swap y memoria disponible; considerar redimensionar.
- Disco: revisar logs, archivos temporales y snapshots; considerar ampliar el disco.

El load average se muestra como diagnóstico, pero no genera alertas en el MVP. Los umbrales de backup y el estado `STALE` no forman parte del motor de alertas de saturación.

### 3.5 `CreateDropletRequest`

```rust
pub struct DropletName(String); // validado en el constructor
pub struct RegionSlug(String);
pub struct SizeSlug(String);

pub enum ImageRef { Id(u64), Slug(String) }
pub enum SshKeyRef { Id(u64), Fingerprint(String) }

pub struct CreateDropletRequest {
    pub name: DropletName,
    pub region: RegionSlug,
    pub size: SizeSlug,
    pub image: ImageRef,
    pub ssh_keys: Vec<SshKeyRef>,
    pub backups: bool,
    pub ipv6: bool,
    pub monitoring: bool,
    pub tags: Vec<String>,
}

pub struct CreateDropletQuote {
    pub request: CreateDropletRequest,
    pub monthly_cost_usd: Decimal,
    pub catalog_fetched_at: OffsetDateTime,
}
```

Validaciones obligatorias antes del `POST`:

- `name`: 1–63 caracteres, ASCII, letras/dígitos, `.` o `-`; debe empezar y terminar con letra o dígito. Se rechazan controles y espacios. La UI debe advertir si ya existe un Droplet con el mismo nombre, aunque la API permita duplicados.
- `region`: slug en minúsculas que exista en `/v2/regions`, con `available == true`.
- `size`: slug que exista en `/v2/sizes`, esté disponible en la región elegida y tenga `price_monthly` válido.
- `image`: id o slug de una imagen de distribución disponible para la región. En el MVP no se usan imágenes privadas, snapshots ni backups como imagen base.
- `ssh_keys`: **al menos una** SSH key de la cuenta (`GET /v2/account/keys`). No se crean Droplets sin llave en el MVP; se evita la autenticación por contraseña enviada por correo.
- `tags`: máximo 20, sin duplicados, 1–255 caracteres, caracteres `[A-Za-z0-9._:-]`, sin vacíos.
- `backups`, `ipv6`, `monitoring`: booleanos; `monitoring` se propone `true` por defecto y la UI advierte que desactivarlo deja sin telemetría al Droplet.
- `user_data` no se expone en el MVP para no incorporar contenido arbitrario que pueda contener secretos.
- La cotización (`CreateDropletQuote`) se genera solo con catálogos (`sizes`, `regions`, `images`, `ssh keys`) no mayores a 6 horas; si están vencidos se debe refrescar antes de habilitar la creación. Si el refresco falla, la creación queda deshabilitada y se informa el motivo.
- La UI bloquea el envío mientras hay una creación en curso; el servicio de aplicación también aplica un candado de operación única.

Mapeo al cuerpo del `POST /v2/droplets`: `name`, `region`, `size`, `image`, `ssh_keys`, `backups`, `ipv6`, `monitoring`, `tags`. La petición no lleva `user_data`, `backup_policy`, `volumes` ni `vpc_uuid` en el MVP.

### 3.6 `DeleteDropletConfirmation`

```rust
pub struct DropletDeletionPreview {
    pub id: DropletId,
    pub name: String,
    pub ip_v4: Option<Ipv4Addr>,
    pub region: String,
    pub size_slug: String,
    pub monthly_cost_usd: Decimal,
}

pub struct DeleteDropletConfirmation {
    pub preview: DropletDeletionPreview,
    pub typed_name: String,
    pub acknowledged_irreversible: bool,
    pub confirmed_at: OffsetDateTime,
}
```

Validaciones y secuencia:

1. La vista previa debe contener **nombre, ID, IP, región y costo mensual estimado** y mostrarse en el primer modal con una advertencia de irreversibilidad.
2. La primera confirmación es explícita (el usuario avanza desde el modal de vista previa).
3. La segunda confirmación exige que el usuario tipee el nombre exacto; la comparación es sensible a mayúsculas y no recorta espacios. El botón `Eliminar` permanece deshabilitado hasta que `typed_name == preview.name`.
4. `acknowledged_irreversible == true`; `preview.id` es el Droplet objetivo.
5. Inmediatamente antes del `DELETE`, la app vuelve a leer `GET /v2/droplets/{id}` y compara al menos ID, nombre, región, IPv4 y `size_slug` con la vista previa. Si cambiaron, se aborta la eliminación y se muestra una vista previa actualizada para una nueva confirmación.
6. El `DELETE` se envía a `/v2/droplets/{id}`, nunca por nombre. Un `204` sin cuerpo es éxito; un `404` se informa como "no existe" y se refresca la lista.
7. No hay reintentos automáticos. Si la respuesta es ambigua (timeout, error de red, 5xx), se consulta el estado real con `GET /v2/droplets/{id}` antes de decidir nada; si sigue existiendo, no se reenvía el `DELETE` sin una nueva acción explícita.

## 4. Integración con DigitalOcean API v2

Base URL: `https://api.digitalocean.com`. Todas las peticiones usan `Authorization: Bearer <token>` y `Accept: application/json`. El token se obtiene del puerto de credenciales; nunca se pasa a la UI ni se registra.

### 4.1 Endpoints de lectura

| Propósito | Endpoint | Notas |
| --- | --- | --- |
| Listar Droplets estándar | `GET /v2/droplets?per_page=200&page={n}` | Paginado; `links.pages.next` / `meta.total`. |
| Listar Droplets GPU | `GET /v2/droplets?type=gpus&per_page=200&page={n}` | La API omite GPU por defecto; deduplicar por ID. |
| Obtener Droplet | `GET /v2/droplets/{droplet_id}` | Reconciliación y verificación previa al `DELETE`. |
| Buscar por nombre exacto | `GET /v2/droplets?name={name}&per_page=200` | Nombre exacto, case-insensitive; no combinar con `tag_name` ni `type`. Para reconciliar creación. |
| Métricas CPU | `GET /v2/monitoring/metrics/droplet/cpu` | Query: `host_id`, `start`, `end` (UNIX timestamp). |
| Memoria total | `GET /v2/monitoring/metrics/droplet/memory_total` | Mismos query params. |
| Memoria disponible | `GET /v2/monitoring/metrics/droplet/memory_available` | Mismos query params. |
| Disco libre | `GET /v2/monitoring/metrics/droplet/filesystem_free` | Mismos query params; leer `mountpoint`. |
| Disco total | `GET /v2/monitoring/metrics/droplet/filesystem_size` | Mismos query params. |
| Load 1 minuto | `GET /v2/monitoring/metrics/droplet/load_1` | Mismos query params. |
| Load 5 minutos | `GET /v2/monitoring/metrics/droplet/load_5` | Mismos query params. |
| Load 15 minutos | `GET /v2/monitoring/metrics/droplet/load_15` | Mismos query params. |
| Backups del Droplet | `GET /v2/droplets/{droplet_id}/backups?per_page=200&page={n}` | Clave `backups[]`; `created_at`, `id`. |
| Snapshots del Droplet | `GET /v2/droplets/{droplet_id}/snapshots?per_page=200&page={n}` | Clave `snapshots[]`; `created_at`, `id`. |
| Política de backups | `GET /v2/droplets/{droplet_id}/backups/policy` | `backup_enabled`, `backup_policy.plan`, `next_backup_window`. |
| Tamaños y precios | `GET /v2/sizes?per_page=200&page={n}` | `slug`, `vcpus`, `memory`, `disk`, `price_monthly`, `regions`, `available`. |
| Regiones | `GET /v2/regions?per_page=200&page={n}` | `slug`, `available`, `sizes`. |
| Imágenes de distribución | `GET /v2/images?type=distribution&per_page=200&page={n}` | Solo para el formulario de creación. |
| SSH keys de la cuenta | `GET /v2/account/keys?per_page=200&page={n}` | Para el selector de claves. |

Paginación: el cliente recorre las páginas necesarias con `per_page=200`, usando `page` y verificando que la URL base sea siempre `https://api.digitalocean.com`; no sigue URLs arbitrarias de `links`. Se impone un límite de seguridad de páginas por operación.

### 4.2 Endpoints de escritura

| Propósito | Endpoint | Comportamiento esperado |
| --- | --- | --- |
| Crear Droplet | `POST /v2/droplets` | `202 Accepted` con `droplet` (normalmente `status: new`) y `links.actions[]`. No es el resultado final de la creación. |
| Consultar acción | `GET /v2/actions/{action_id}` | Solo si la respuesta de creación trae `links.actions[].href`; estados `in-progress`, `completed`, `errored`. |
| Eliminar Droplet | `DELETE /v2/droplets/{droplet_id}` | `204 No Content`; sin cuerpo. |

La lectura del Droplet y las acciones de seguimiento son opcionales en el camino feliz del alta, pero necesarias para reconciliación y feedback. La UI no depende de la URL de acción: si no hay action ID, muestra el Droplet en estado `new` y refresca la lista.

### 4.3 Normalización de métricas

Ventana por defecto: se solicitan 5 minutos (`start = now - 300 s`, `end = now`) para CPU y el resto de métricas; se usan los últimos puntos disponibles. La ventana debe contener al menos dos muestras para CPU.

Respuesta relevante de Monitoring:

```json
{
  "data": {
    "result": [
      {
        "metric": { "host_id": "222651441", "mode": "idle" },
        "values": [[1635386880, "122901.18"], [1635387000, "123020.92"]]
      }
    ],
    "resultType": "matrix"
  },
  "status": "success"
}
```

- El `metric.host_id` debe coincidir con el Droplet consultado.
- CPU: las series por `mode` son contadores acumulados; se requieren los modos `idle`, `iowait`, `irq`, `nice`, `softirq`, `steal`, `system` y `user`. Se toman los dos últimos timestamps comunes y se calcula:

  ```text
  delta_total = Σ_m (valor_m(t2) - valor_m(t1))
  delta_idle  = valor_idle(t2) - valor_idle(t1)
  cpu_percent = (delta_total > 0)
      ? 100 * (delta_total - delta_idle) / delta_total
      : None
  ```

  Si faltan modos, hay menos de dos puntos comunes, algún delta es negativo o el resultado sale de `0..=100`, `cpu_percent` es `None` y se registra un warning sin datos sensibles.
- Memoria: `memory_total` y `memory_available` se expresan en bytes; se usa el último timestamp común y `memory_percent = 100 * (total - available) / total`. Si falta alguna serie o el total es 0, es `None`.
- Disco: `filesystem_free` y `filesystem_size` se expresan en bytes. Se elige el resultado de `mountpoint == "/"` (si hay varios, el de mayor tamaño); `disk_percent = 100 * (size - free) / size`. Si no hay raíz o el tamaño es 0, es `None`.
- Load average: último valor de cada `/load_1`, `/load_5` y `/load_15`; se completa `LoadAverage` solo si los tres están disponibles.
- `status` distinto de `success`, `result` vacío o respuestas sin datos no son errores de red: se traducen a campos `None`/`Unavailable` según corresponda.
- Si el agente de monitoreo no está instalado o no hay series, el snapshot resultante es `Unavailable` (no `Fresh` con ceros).
- Los valores porcentuales se validan como finitos y en `0..=100`; no se recortan silenciosamente.

### 4.4 Errores, rate limits y degradación

Taxonomía mínima del cliente (`ApiError`), siempre con `operation` y `request_id` cuando la API lo provea:

- `Unauthorized` (HTTP 401) — token inválido/rechazado.
- `Forbidden` (HTTP 403) — alcance insuficiente o acción no permitida.
- `RateLimited { retry_after }` (HTTP 429).
- `Upstream { status }` (5xx).
- `NotFound` (HTTP 404).
- `Network` / `Timeout`.
- `InvalidResponse` (JSON o contrato inválido).
- `Validation` (datos locales inválidos antes de salir).

Política:

| Situación | GET / lectura | POST / DELETE (escritura) |
| --- | --- | --- |
| 401 | Error `Unauthorized`; no reintentar. Se pide revisar el token. | Igual; no reintentar. |
| 403 | Error `Forbidden`; no reintentar. En escritura, deshabilitar acciones de escritura para la sesión hasta cambiar token. | Igual. |
| 429 | Respetar `Retry-After`; si no existe, `ratelimit-reset`; si tampoco, backoff exponencial con jitter. Reintento acotado. | No reintentar automáticamente; mostrar el tiempo de espera y permitir reintento manual. |
| 5xx | Backoff exponencial con jitter; tras agotar intentos, usar caché SQLite como `Stale`. | No reintentar; reconciliar estado real y pedir acción del usuario. |
| Error de red/timeout | Igual que 5xx: reintento acotado y luego caché `Stale`. | No reintentar; reconciliar estado real. |
| 404 | `NotFound`; no reintentar. | En `DELETE`, informar; en GET de reconciliación, indicar que ya no existe. |

Detalles:

- Backoff base propuesto para GET: `500 ms × 2^(intento-1)` con jitter del 20 %, máximo 4 intentos totales y tope de espera automática de 120 s. Si el `Retry-After` supera ese tope, se devuelve `RateLimited` con el tiempo restante y el planificador no bloquea la UI.
- `Retry-After` puede venir en segundos o como fecha HTTP; se soportan ambos formatos.
- Se mantiene un limitador compartido entre todas las operaciones, alimentado por los headers de rate limit. Si `ratelimit-remaining` llega a 0, se espera hasta `ratelimit-reset` antes de lanzar nuevas peticiones. La app evita ciclos de refresco solapados.
- En fallos de lectura, la app usa el último snapshot persistido y marca `stale = true`; si no existe caché, `Unavailable`. Un error 401/403 no se oculta detrás de la caché: la UI muestra el error y el estado de los datos cacheados.
- Los estados `Stale`/`Unavailable` muestran su marca de tiempo; nunca se presentan como datos frescos.
- Las operaciones mutantes nunca se reintentan automáticamente. Ante un resultado ambiguo:
  - **Alta:** no se reenvía el `POST`. Se consulta `GET /v2/droplets?name={name}` y se comparan las coincidencias por `created_at` posterior al inicio de la solicitud; si hay exactamente una, se reconcilia como creada; si hay cero o varias, se informa y se deja al usuario decidir.
  - **Baja:** se consulta `GET /v2/droplets/{id}`; si devuelve 404, se considera eliminada; si sigue existiendo, se informa y no se reenvía el `DELETE` sin nueva confirmación explícita.
- Las escrituras exitosas se registran en la auditoría local; los fallos también (sin secretos).
- La UI no muestra respuestas crudas de la API; muestra errores normalizados y el `request_id` para soporte.

### 4.5 Scopes recomendados

- **Lectura:** `droplet:read`, `monitoring:read`, `image:read`, `sizes:read`, `regions:read`, `ssh_key:read`, `tag:read`.
- **Escritura:** además `droplet:create`, `droplet:delete` y `tag:create` si se envían tags.

El cliente no puede verificar scopes de antemano; un `403` en una operación de escritura deshabilita las acciones mutantes de la sesión y muestra la explicación.

## 5. Persistencia local y credenciales

### 5.1 SQLite

- Archivo: `$XDG_DATA_HOME/dropletspv-dashboard/state.db` (o `~/.local/share/dropletspv-dashboard/state.db`). Directorio y archivo con permisos de usuario; no se guarda el token.
- `rusqlite` con SQLite del sistema; operaciones en `spawn_blocking` o hilo dedicado, nunca en el hilo de GTK.
- Migraciones versionadas, forward-only, con versión registrada y tests de idempotencia.
- Esquema inicial propuesto:

| Tabla | Contenido |
| --- | --- |
| `schema_migrations` | Versión aplicada y timestamp. |
| `droplets` | Último `DropletSummary` por ID (campos escalares y JSON auxiliar acotado); `fetched_at`. |
| `metric_samples` | Historial corto por Droplet: CPU, memoria, disco, load 1/5/15, `fetched_at`. |
| `backup_state` | `backup_status`, `last_backup_at`, `last_snapshot_at`, plan, fin de ventana, `fetched_at`. |
| `catalog_cache` | JSON validado de `sizes`, `regions`, `images` y `ssh_keys` con `fetched_at`. |
| `config` | Intervalo de polling, umbrales, ventanas, cooldown, `backup_grace`, preferencias. |
| `mutation_audit` | `at`, `action`, `droplet_id`, `droplet_name`, resultado y detalle sin secretos. |

- Retención de `metric_samples`: por defecto 24 horas y un máximo de 500 muestras por Droplet; se poda al escribir. El historial permite reconstruir el estado del motor de alertas al iniciar.
- La caché SQLite es una copia de degradación, no la fuente de verdad. Sus datos se muestran con su `fetched_at` y estado `Stale` cuando corresponda.
- La configuración nunca incluye el token ni headers de autenticación.
- La auditoría de mutaciones registra fecha UTC, acción, ID/nombre del Droplet, resultado y código normalizado. No registra token, `Authorization`, cuerpos completos ni datos de SSH.

### 5.2 Credenciales

- El token se guarda como un ítem de Secret Service (GNOME Keyring) con atributos estables: servicio `dropletspv-dashboard`, cuenta `digitalocean-api-token`; etiqueta "DigitalOcean API token — dropletspv-dashboard".
- La implementación usa D-Bus Secret Service (crate `secret-service`) y la colección por defecto del usuario. Si el llavero no está disponible o está bloqueado, se devuelve un error de credenciales; **no existe fallback a archivo, SQLite, variable de entorno ni texto plano**.
- La UI solo muestra "Token configurado" / "Token no configurado" y permite reemplazarlo o eliminarlo. Nunca muestra el valor guardado.
- El token se maneja en memoria con un tipo que redacta su `Debug`/`Display` (`secrecy`/`zeroize`) y se envía únicamente a `api.digitalocean.com`.
- Al cambiar o eliminar el token se invalida el cliente HTTP autenticado, se limpia el estado de capacidad de escritura y se reprograma el refresco.
- Las pruebas usan un `FakeSecretStore` en memoria y tokens ficticios; la integración real con GNOME Keyring se prueba manualmente o con un test marcado como ignorado que requiere sesión D-Bus.

## 6. Logging, redacción y observabilidad

- `tracing` + `tracing-subscriber`; formato estructurado (JSON o campos clave-valor) hacia stderr/journald. Sin servicio remoto de telemetría.
- Campos permitidos: timestamp, nivel, crate/componente, evento, operación, `request_id`, método, path de API sin query sensible, status, duración, `droplet_id`, `retry_after_s`.
- **Nunca** se registran: token, header `Authorization`, `Bearer ...`, cuerpos de request/response de creación/eliminación, contenido de `user_data`, credenciales de SSH ni secretos de llavero.
- La redacción es centralizada en `crates/observability`:
  - filtro por nombres de campo sensibles (`authorization`, `token`, `secret`, `password`);
  - scrubbing de patrones de token de DigitalOcean (`dop_v1_`, `doo_v1_`, `dor_v1_`) y de valores `Bearer ...`;
  - tests que capturan la salida del subscriber y verifican que un token ficticio no aparece.
- El cliente HTTP añade un `User-Agent` identificable de la aplicación y no incluye el token en URLs ni en logs.
- Los errores normalizados que llegan a la UI incluyen categoría, mensaje seguro y `request_id`; nunca el token ni el cuerpo de la petición.

## 7. Arquitectura de aplicación y UI

### 7.1 Casos de uso y puertos

Puertos (definidos en `domain`, implementados por adaptadores):

- Lectura de Droplets y catálogos (`api_client`).
- Lectura de métricas, backups, snapshots y políticas (`api_client`).
- Mutaciones de Droplets (`api_client`).
- Caché y configuración (`storage`).
- Almacenamiento de token (`credentials`).
- Reloj (`Clock`) inyectable para pruebas de histéresis.

Casos de uso en `app`:

- `RefreshDashboard`: lista Droplets, recupera caché si falla, coordina métricas y backups; produce un `DashboardViewModel`.
- `RefreshMetrics`: obtiene series y construye snapshots; actualiza caché e historial; ejecuta el motor de alertas con las muestras `Fresh`.
- `RefreshBackups`: actualiza backups, snapshots y políticas con menor frecuencia.
- `LoadCachedDashboard`: carga inmediata del último estado al arrancar, marcado como `Stale` hasta que termine el refresco.
- `SaveToken` / `ClearToken` / `UpdateSettings`.
- `PrepareCreate`, `ExecuteCreate`, `PrepareDelete`, `ExecuteDelete`.

El planificador de sondeo vive en `app`: intervalo por defecto 60 s (configurable), sin ciclos solapados, con backoff ante errores y presupuesto de rate limit. `stale_after` se deriva como `max(2 × poll_interval, 120 s)`. Backups/políticas se refrescan cada 15 minutos; catálogos cada 6 horas y al abrir el formulario de creación. Si el presupuesto de la API no alcanza, se difieren métricas/backups y se conserva la caché marcada como `Stale`; nunca se bloquea el hilo de UI.

### 7.2 View model de la UI

```text
DashboardViewModel
├── droplets: Vec<DropletView>
│   ├── summary: DropletSummary
│   ├── metrics: DropletMetricsSnapshot
│   └── alerts: Vec<AlertState>
├── total_monthly_cost_usd: Decimal
├── overall_staleness: Staleness
├── last_success_at: Option<OffsetDateTime>
├── last_error: Option<UserFacingError>
├── token_configured: bool
└── writes_enabled: bool
```

- La UI no deriva cálculos de negocio ni interpreta JSON; consume este modelo.
- `writes_enabled` comienza habilitado si hay token; pasa a `false` ante un `403` de escritura y se restablece al cambiar el token.
- Los errores de autenticación/red se muestran como banner y no se ocultan aunque haya caché.

### 7.3 UI GTK4/libadwaita

- `AdwApplication` + `AdwApplicationWindow`; ventana principal con lista de Droplets y detalle del seleccionado. Se usan widgets nativos de GTK4/libadwaita y `AdwDialog` para modales de creación/eliminación. Sin WebView ni runtime JS.
- Lista: nombre, estado, región, IPv4, badge de severidad de alertas, costo mensual, estado/antigüedad de backups y snapshots, indicador `STALE`.
- Cabecera: total mensual estimado, última actualización, botón de refresco manual.
- `AdwBanner` para `STALE`, errores y aviso de token ausente/no autorizado.
- Detalle: CPU, memoria, disco, load average, alertas con métrica, ventana/duración, valor actual vs. umbral y acción sugerida, costo del plan, backups/snapshots, tags.
- Preferencias: token (solo estado, nunca valor), intervalo de polling y umbrales/ventanas/cooldown por métrica.
- Sin configurar token: pantalla de onboarding. Si hay caché local, puede mostrarse como `Stale` con aviso; nunca como `Fresh`.
- Botones de escritura deshabilitados si `writes_enabled == false`. La UI bloquea el doble envío mientras hay una petición en curso.
- El hilo principal de GTK nunca ejecuta HTTP, SQLite ni acceso al llavero.

### 7.4 Integración async con GTK

- `dashboard` crea un runtime de Tokio multi-hilo y un servicio de aplicación que consume puertos.
- La UI se comunica con el servicio mediante canales; las actualizaciones se aplican en el hilo principal de GLib (`glib::MainContext`). Los comandos del usuario se envían al worker de Tokio.
- El servicio no expone tipos de infraestructura a la UI.
- Al cerrar la aplicación se cancelan tareas de sondeo y se cierra el runtime correctamente.

### 7.5 Flujos de creación y eliminación en UI

**Crear:**

1. Abrir formulario y refrescar catálogos (`regions`, `sizes`, `images`, `ssh_keys`) si están vencidos.
2. Validar campos y restricciones de la sección 3.5.
3. Generar `CreateDropletQuote` y mostrar resumen: nombre, región, tamaño (vCPU/RAM/disco), imagen, SSH keys, backups, IPv6, tags y **costo mensual estimado del plan**, aclarando que backups/snapshots/transferencia no están incluidos.
4. Confirmación explícita del usuario; solo entonces invocar `ExecuteCreate`.
5. Bloquear el envío mientras está en curso; nunca reintentar automáticamente el `POST`.
6. Si hay `action_id`, reflejar el estado de la acción; si no, refrescar la lista y mostrar el Droplet en estado `new`.

**Eliminar:**

1. Abrir modal con nombre, ID, IP, región y costo mensual estimado + advertencia de irreversibilidad.
2. Primera confirmación explícita.
3. Segunda confirmación: campo de texto; tipear el nombre exacto; botón deshabilitado hasta coincidencia exacta.
4. Releer el Droplet y comparar con la vista previa antes del `DELETE`; si cambió, abortar y mostrar nueva vista previa.
5. Enviar `DELETE` por ID, sin reintentos automáticos; mostrar resultado y refrescar.
6. Registrar el resultado en la auditoría local.

## 8. Estrategia de pruebas

- **Dominio:** validaciones de nombres/regiones/sizes/imágenes/SSH/tags, serialización y deserialización de DTO, mapeo de estados y `BackupStatus`, cálculo de costos y totales con `Decimal`, validaciones de `DeleteDropletConfirmation`.
- **Alertas:** tests de tabla para `Ok → Warning → Critical`, permanencia y liberación con histéresis, ventana mínima, cooldown, picos transitorios y datos `Stale`/`Unavailable` que no limpian alertas.
- **Métricas:** fixtures de Monitoring con CPU por modos, memoria, disco y load; casos de datos incompletos, contadores negativos, `result` vacío, agente ausente y ventanas sin dos muestras.
- **API:** `wiremock` para paginación, 401, 403, 429 con `Retry-After`/`ratelimit-reset`, 5xx, timeout, ausencia de reintentos en escrituras, reconciliación y redacción de logs. Fixtures con tokens falsos e IPs de ejemplo (rangos de documentación).
- **Storage:** migraciones, roundtrip de caché, retención, lectura de `Stale`, configuración y auditoría en SQLite temporal.
- **Credenciales:** `FakeSecretStore`; prueba manual/ignorada contra GNOME Keyring. Un `SecretStore` real nunca se usa en tests automáticos.
- **UI/app:** tests de casos de uso con puertos falsos y del `DashboardViewModel`; la UI GTK se valida manualmente en Fedora con los paquetes de desarrollo. Los tests no requieren red, display ni tokens reales.

Cada PR debe añadir las pruebas de la funcionalidad que introduce y no debe incluir secretos reales.

## 9. Plan de PRs y criterios de aceptación

> **Nota de numeración.** Este SPEC se entrega como **PR #2** (rama `docs/add-spec`). Por eso, los hitos solicitados como "PR #2" a "PR #6" se abrirán en GitHub como **PR #3 a #7**. La columna "Hito solicitado" conserva la numeración original para no perder las referencias; la columna "PR real previsto" refleja el número que se espera al abrirlos. Antes de cada apertura se verificará el número real y se actualizará el PR correspondiente.

| Hito solicitado | PR real previsto | Alcance |
| --- | --- | --- |
| PR #2 — Scaffolding Cargo + `domain` + `alerting` | **PR #3** | Workspace, `domain`, `alerting` y pruebas unitarias de contratos/histéresis. |
| PR #3 — `storage` + `keyring` | **PR #4** | SQLite con migraciones y `credentials` sobre Secret Service; dobles de prueba. |
| PR #4 — `api_client` | **PR #5** | Cliente HTTP, rate limit/backoff, `metrics`, `observability` (redacción) y tests con mocks. |
| PR #5 — UI GTK4/libadwaita MVP | **PR #6** | Casos de uso de lectura en `app`, UI de lista, `STALE`, alertas, costos y backups; binario y wiring. |
| PR #6 — Crear/Eliminar Droplet | **PR #7** | Casos de uso de escritura, formulario/resumen de costo y doble confirmación; auditoría y reconciliación. |

Notas de alcance del plan:

- El crate `metrics` no tenía un PR propio en la lista solicitada; se entrega con `api_client` porque su responsabilidad es normalizar las series del Monitoring API. Sus funciones son puras y se testean sin red.
- Los casos de uso de lectura de `app` se entregan junto con la UI; los de escritura, junto con los flujos de crear/eliminar.
- El PR #2 (este documento) no incluye código Rust.

### 9.1 Criterios por PR

**PR #3 (hito 2) — scaffolding + `domain` + `alerting`:**

- [ ] `cargo` resuelve el workspace y los crates incluidos en el PR compilan en Fedora.
- [ ] Están definidos y testeados los contratos de `DropletSummary`, `DropletMetricsSnapshot`, `AlertState`, `AlertRule`, `CreateDropletRequest` y `DeleteDropletConfirmation`.
- [ ] Tests unitarios de validaciones de creación/eliminación y de histéresis (entrada, escalado, liberación, cooldown, picos transitorios, datos no frescos).
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test` pasan.
- [ ] Cero `unsafe`; no se introducen adaptadores de red, DB, llavero ni GTK.

**PR #4 (hito 3) — `storage` + `credentials`:**

- [ ] Migraciones versionadas con test de aplicación y reaplicación.
- [ ] La caché persiste y recupera Droplets, métricas, backups y catálogos; la retención/historial está testeada.
- [ ] El token solo se persiste/lee vía Secret Service; no hay fallback a texto plano ni escritura del token en SQLite.
- [ ] Errores de llavero no disponible/bloqueado tienen manejo explícito; tests con `FakeSecretStore`.
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test` pasan.

**PR #5 (hito 4) — `api_client` + `metrics` + `observability`:**

- [ ] Listado paginado de Droplets (incluido `type=gpus`), obtención individual, backups, snapshots, policy, sizes, regions, images y SSH keys implementados.
- [ ] Parseo validado de CPU, memoria, disco y load; tests con fixtures y casos de datos faltantes/invalidos.
- [ ] 401/403/429/5xx/timeout con la política de la sección 4.4; se respetan `Retry-After`, `ratelimit-reset` y backoff con jitter.
- [ ] Escrituras sin reintentos automáticos; reconciliación de creación/eliminación testeada.
- [ ] Logs estructurados con redacción centralizada; test que demuestra que token/Authorization no aparecen.
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test` pasan.

**PR #6 (hito 5) — UI GTK4/libadwaita MVP:**

- [ ] La app arranca en Fedora y muestra la lista de Droplets con costo total, alertas, backups/snapshots y estado `STALE`/errores.
- [ ] El token se configura desde la UI y solo se muestra su estado; la UI no depende de `api_client`, `storage`, `credentials`, `reqwest`, `rusqlite` ni `secret-service`.
- [ ] Casos de uso de lectura en `app` con puertos falsos testeados; actualizaciones de UI en el hilo principal sin bloqueo.
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test` pasan.

**PR #7 (hito 6) — crear/eliminar:**

- [ ] Formulario de creación con validaciones y catálogos actualizados; resumen de costo antes del `POST`; doble envío bloqueado.
- [ ] Eliminación con vista previa (nombre, ID, IP, región, costo), primera confirmación y segunda confirmación tipeando el nombre exacto; botón deshabilitado hasta coincidencia.
- [ ] Relectura antes del `DELETE`, operación por ID y reconciliación ante resultados ambiguos; sin reintentos automáticos.
- [ ] Auditoría local de acciones exitosas/fallidas.
- [ ] Tests unitarios de validaciones, confirmaciones y reconciliación; tests con mock para `POST`/`DELETE`.
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test` pasan.

## 10. Quality gate para Fedora

Prerrequisitos de build en Fedora (instalación única):

```bash
sudo dnf install rust cargo gtk4-devel libadwaita-devel sqlite-devel pkgconf-pkg-config
```

Para las pruebas manuales de credenciales se requiere una sesión de escritorio con GNOME Keyring/D-Bus; los tests automáticos no lo requieren.

Cada PR de código debe pasar, desde la raíz del workspace:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

- No se aceptan warnings de Clippy ni tests omitidos injustificadamente.
- Las pruebas no deben necesitar red, tokens reales ni un display; los tests de UI se complementan con una verificación manual documentada en el PR.
- `unsafe` está prohibido en los crates propios; cualquier excepción requerirá justificación documentada en el PR y en el código.
- Los archivos de fixtures y logs no contienen secretos reales.

## 11. Referencias

- DigitalOcean Droplets API: <https://docs.digitalocean.com/reference/api/reference/droplets/>
- DigitalOcean Monitoring API: <https://docs.digitalocean.com/reference/api/reference/monitoring/>
- Tamaños/precios: <https://docs.digitalocean.com/reference/api/reference/sizes/>
- Regiones: <https://docs.digitalocean.com/reference/api/reference/regions/>
- Imágenes: <https://docs.digitalocean.com/reference/api/reference/images/>
- SSH keys: <https://docs.digitalocean.com/reference/api/reference/ssh-keys/>
- Acciones: <https://docs.digitalocean.com/reference/api/reference/actions/>
- Rate limits: <https://docs.digitalocean.com/reference/api/reference/#rate-limit>
- Política de backups y precios: <https://docs.digitalocean.com/products/backups/details/pricing/>

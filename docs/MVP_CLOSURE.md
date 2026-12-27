# Cierre del MVP — dropletspv-dashboard

- **Fecha:** 2026-12-26
- **Base:** `main` en `7b45506` (merge del PR #8) + PR #9.
- **Alcance del PR #9:** documentación, checklist de cierre, plantilla `.desktop` e instalación local. Sin cambios de lógica de negocio.
- **Normativa:** [`CONSTITUTION.md`](../CONSTITUTION.md) y [`SPEC.md`](../SPEC.md).

## 1. Definición de "Done" de la constitución (§6)

| Requisito | Estado | Evidencia |
| --- | --- | --- |
| Compila limpio en Fedora | **Cumplido** | Gate completo en contenedor rootless Fedora 45 con `gtk4-devel`, `libadwaita-devel`, `glib2-devel`, `pkgconf-pkg-config`, `rustfmt` y `clippy`; la UI y el binario compilan. El CI de GitHub usa Ubuntu con `libgtk-4-dev`/`libadwaita-1-dev`. |
| Maneja 401/403/429/5xx y modo `STALE` sin caídas | **Cumplido** | Tests de `api_client` para 401/403/429/5xx/timeout, `Retry-After`, `ratelimit-reset` y backoff; tests de `app` de caché/`STALE`; la UI muestra banners `STALE`/`UNAVAILABLE`/error y deshabilita escrituras tras 403. |
| Pruebas unitarias de serialización, costos/backups, motor de alertas y validaciones de creación/eliminación | **Cumplido** | 200 tests en el workspace (alerting 17, api_client 35, app 31, credentials 4, domain 58, metrics 21, observability 7, storage 20, UI 7), con 1 prueba live ignorada y justificada. |

## 2. Alcance del MVP (constitución §1 / SPEC §1.1)

- [x] Listado de Droplets con nombre, ID, IP, región, tamaño/plan, tags, estado y costo mensual.
- [x] CPU, memoria, disco y load con marcas `Fresh`/`Stale`/`Unavailable`.
- [x] Alertas visuales con umbrales configurables, histéresis, releases, ventana sostenida, cooldown y acción sugerida.
- [x] Estado y antigüedad de backups y snapshots, con `BackupStatus`.
- [x] Costo mensual estimado por Droplet y total de la cuenta.
- [x] Creación y eliminación con salvaguardas de la constitución.
- [x] UI nativa GTK4/libadwaita sin WebView.
- [x] SQLite para caché, historial y configuración; Secret Service para el token.
- [x] Binario nativo (`target/release/dropletspv-dashboard`) y plantilla `.desktop` con instalación local documentada.

## 3. No objetivos y límites (constitución §1 / SPEC §1.2–§1.3)

- [x] Sin panel multi-tenant ni gestión de varias cuentas.
- [x] Sin reemplazo de Terraform/OpenTofu ni infraestructura como código.
- [x] Sin auto-remediación, autoescalado ni mutaciones automáticas o programadas.
- [x] Sin operaciones de ciclo de vida distintas de crear/eliminar (power, resize, rebuild, etc.).
- [x] Sin crear/eliminar snapshots/backups ni cambiar políticas de backup.
- [x] Sin volúmenes, firewalls, DNS, VPCs, load balancers, bases de datos, Kubernetes ni imágenes personalizadas.
- [x] Sin creación de Droplets GPU; el listado incluye `type=gpus` como lectura.
- [x] Sin costos de backups, snapshots, transferencia, IPs reservadas ni impuestos en el total.
- [x] Sin notificaciones remotas, telemetría remota ni sincronización entre máquinas.
- [x] Sin OAuth; token personal en el llavero.
- [ ] Empaquetado RPM formal/Flatpak: **diferido a v1.1** (SPEC §1.2 lo excluye del MVP funcional).
- [x] La API no expone scopes: la app no los introspecciona; las escrituras se deshabilitan tras un `403` (SPEC §1.3).
- [x] Métricas sin agente: se representa `Unavailable`, no `Fresh`.
- [x] Reconciliación de operaciones ambiguas sin reintentos ciegos.
- [x] Respeto de headers de rate limit; backoff con jitter.
- [x] Listado de GPU mediante consulta adicional `type=gpus`.

## 4. Criterios por capacidad (SPEC §9.1)

### Dominio y alertas

- [x] Contratos `DropletSummary`, `DropletMetricsSnapshot`, `AlertState`, `AlertRule`, `CreateDropletRequest`, `DeleteDropletConfirmation`.
- [x] Validaciones de creación/eliminación y costos.
- [x] Histéresis: entrada, escalado, liberación, cooldown, picos transitorios y datos no frescos.
- [x] Cero `unsafe` en crates propios; dominio sin I/O, GTK ni adaptadores.

### Storage y credenciales

- [x] Migraciones versionadas (v1–v3), test de aplicación e idempotencia; v3 reconstruye `mutation_audit` preservando filas.
- [x] Caché de Droplets, métricas, backups, catálogos, configuración y auditoría.
- [x] Retención de métricas (24 h / 500 muestras) e historial para reconstruir alertas.
- [x] Token exclusivamente vía Secret Service; sin fallback a texto plano, SQLite, entorno o logs.
- [x] Errores de llavero no disponible/bloqueado tratados explícitamente; tests con `FakeSecretStore`.
- [x] Live test de Secret Service marcado `#[ignore]` y ejecutable manualmente.

### API client, métricas y observabilidad

- [x] Listado paginado de Droplets (incluido `type=gpus`), obtención individual, backups, snapshots, policy, sizes, regions, images y SSH keys.
- [x] Parseo validado de CPU, memoria, disco y load; fixtures, faltantes e inválidos.
- [x] 401/403/429/5xx/timeout, `Retry-After`, `ratelimit-reset`, backoff con jitter y máximo de intentos.
- [x] Escrituras sin reintento automático; reconciliación de creación/eliminación testeada.
- [x] Logs JSON estructurados y redacción central; token/`Authorization` fuera de logs y errores.
- [x] Catálogos con caché y refresco de 6 h; formulario de creación y scheduler.

### UI y flujos de lectura

- [x] La app arranca y muestra lista/detalle con costo total, alertas, backups/snapshots, `STALE`, `UNAVAILABLE` y errores.
- [x] Token configurable desde la UI; solo se muestra su estado.
- [x] La UI no depende de `api_client`, `storage`, `credentials`, `reqwest`, `rusqlite` ni `secret-service`.
- [x] Casos de uso de lectura en `app` con puertos falsos; actualizaciones en el hilo principal de GLib.
- [x] Preferencias de polling, backup grace, umbrales, ventanas y cooldowns.

### Creación y eliminación

- [x] Formulario de creación con catálogos frescos, validaciones, resumen de costo mensual y confirmación explícita.
- [x] Doble envío bloqueado en UI y mediante candado de operación en `app`.
- [x] Eliminación con vista previa (nombre, ID, IP, región, tamaño, costo), checkbox de irreversibilidad y nombre exacto; botón deshabilitado hasta coincidencia.
- [x] Relectura previa al `DELETE`, envío por ID, aborto si cambió la vista previa, reconciliación de resultados ambiguos y sin reintentos ciegos.
- [x] Auditoría local de éxito, rechazo de validación, error HTTP y cancelación; sin secretos.
- [x] Seguimiento básico de `action_ids` con `GET /v2/actions/{id}`.
- [x] Tests de validaciones, confirmaciones, cotización, auditoría, bloqueo 403, reconciliación y cancelaciones con puertos falsos.

### CI y calidad

- [x] Workflow `quality-gate` con `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test`.
- [x] Caché de Cargo con `Swatinem/rust-cache`.
- [x] `quality-gate` verde en GitHub Actions en los PRs #6–#8.
- [x] Gate local en Fedora 45 (contenedor rootless) y en CI Ubuntu.
- [x] `secret_service_live` ignorada en CI para no requerir llavero/display.
- [x] Tests de UI sin display; la verificación de formularios se hizo con un smoke temporal de display.

### Documentación y escritorio

- [x] README con dependencias `dnf`, build, ejecución, tests, scopes, Secret Service, `STALE`, alertas, auditoría y escritorio.
- [x] Checklist de cierre del MVP (este documento).
- [x] Plantilla `.desktop` y notas de instalación local en `~/.local/share/applications/` y `~/.local/bin/`.
- [x] `StartupWMClass` alineado con el application ID `com.acamposve.DropletSpvDashboard`.
- [x] Mejoras diferidas a v1.1 documentadas explícitamente.

## 5. Cómo se verificó

### Fedora 45 (contenedor rootless)

El host de trabajo no tenía `gtk4-devel`, `libadwaita-devel` ni `glib2-devel`; se usó un contenedor rootless Fedora 45 con esas dependencias, GTK 4.24.2, libadwaita 1.10.0 y Rust 1.100.1, sin `sudo` ni instalación en el host. El contenedor se eliminó al terminar.

```text
cargo fmt --check                          -> exit 0
cargo clippy --all-targets -- -D warnings  -> exit 0
cargo test                                 -> 200 passed, 0 failed, 1 ignored
```

La prueba ignorada es `real_secret_service_roundtrip_when_available`; requiere un llavero desbloqueado y se ejecuta manualmente:

```bash
cargo test -p dropletspv-credentials --test secret_service_live -- --ignored
```

### CI

- `.github/workflows/ci.yml`, job `quality-gate`, disparado en `pull_request` hacia `main` y `workflow_dispatch`.
- El runner instala `libgtk-4-dev`, `libadwaita-1-dev` y `pkg-config`; luego `cargo fmt --check`, Clippy y `cargo test`.
- Resultados verdes en los PRs #6, #7 y #8; el PR #9 reejecuta el mismo gate.

### Verificación manual y smoke

- El binario real se compiló y se ejecutó 6 s sobre el display del host con una sesión D-Bus privada y `XDG_DATA_HOME` temporal, sin panics ni errores GTK/Adwaita. El error de llavero de la sesión privada es esperado.
- En el PR #8 se ejecutó un smoke temporal de display con un `DashboardViewModel` falso: se construyeron y actualizaron el formulario de creación y el modal de eliminación sin errores. El test temporal no quedó en el repositorio.
- Los formularios no usan credenciales reales en esos smokes.
- La plantilla `.desktop` pasó `desktop-file-validate` en el host (exit 0).

## 6. Mejoras diferidas a v1.1

- [ ] Empaquetado RPM formal (SPEC/constitución lo dejan fuera del MVP funcional) y Flatpak.
- [ ] Icono propio, metadatos AppStream y publicación de releases.
- [ ] Visor de auditoría dentro de la app y reconciliación guiada para operaciones ambiguas.
- [ ] Tests de UI con display/D-Bus reales en CI (hoy son smoke manual).
- [ ] Job de MSRV (`rust-version = 1.89`) en CI; el gate actual usa Rust estable.
- [ ] `Dependency Review`/`cargo audit` continuo cuando el Dependency graph del repositorio esté habilitado.
- [ ] Auditoría de accesibilidad y localización (la UI está en español).
- [ ] Detección proactiva de scopes si DigitalOcean los expone en el futuro; hoy el bloqueo es reactivo ante `403`.
- [ ] Verificación de firmas/checksums de artefactos de release.

## 7. Notas de consistencia documental

- No se modifican `CONSTITUTION.md` ni `SPEC.md` en este PR: se revisan y se documentan las diferencias operativas.
- `SPEC.md` §10 enumera `sqlite-devel`; la implementación usa `bundled-sqlite` y el README refleja las dependencias reales (`gtk4-devel`, `libadwaita-devel`, `glib2-devel`, `pkgconf-pkg-config`, `rustfmt`, `clippy`, además de `rust`/`cargo`/`gcc`).
- La tabla de plan del `SPEC.md` conserva la numeración original de PRs; la secuencia real fue #1 Constitución, #2 SPEC, #3 dominio/alerting, #4 storage/credentials, #5 api_client/métricas/observabilidad, #6 CI, #7 app/UI, #8 creación/eliminación y #9 cierre documental.
- `SPEC.md` §1.3 enumera los scopes de lectura; para las funciones de snapshots y seguimiento de acciones, el README agrega `snapshot:read` y `actions:read` como scopes recomendados adicionales.

## 8. Resultado

**MVP funcional cerrado.** Los requisitos de la Definición de "Done" de la constitución y los criterios funcionales del SPEC están cubiertos y verificados. El empaquetado formal RPM/Flatpak, el icono propio, el visor de auditoría y otras mejoras de UX/automatización quedan explícitamente para v1.1; nada de eso bloquea el uso diario del binario nativo y la plantilla `.desktop` documentada.

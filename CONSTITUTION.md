# CONSTITUTION — dropletspv-dashboard

- **Versión:** 1.0
- **Fecha:** 2026-12-26
- **Propietario y aprobador:** `acamposve`
- **Estado:** propuesto; requiere aprobación y merge de `acamposve`.

> Este documento es la norma fundacional del proyecto. Toda decisión de diseño, implementación y operación debe ser coherente con él. Cualquier cambio a este documento sigue el mismo flujo de Pull Request descrito en la sección 5.

## 1. Propósito y alcance

`dropletspv-dashboard` es una aplicación de escritorio nativa y liviana para Fedora, orientada a gestionar y monitorear Droplets en DigitalOcean.

El MVP incluye:

- Listado de Droplets activos (nombre, ID, IP, región, tamaño/plan, tags y estado) y su consumo actual.
- Alertas visuales de saturación con umbrales configurables.
- Costo mensual estimado por Droplet y total.
- Estado y antigüedad de backups y snapshots.
- **Creación y eliminación de Droplets**, sujetas a las salvaguardas obligatorias de la sección 3.2.

No objetivos del MVP:

- Panel multi-tenant o gestión de múltiples cuentas/organizaciones.
- Reemplazar Terraform/OpenTofu para aprovisionamiento masivo o infraestructura como código.
- Auto-remediación, autoescalado o cualquier acción mutante automática o programada.
- Ejecutar creación o eliminación de Droplets sin una acción explícita del usuario.

## 2. Stack tecnológico oficial (liviano por diseño)

- **UI / Escritorio:** Rust + **GTK4 / libadwaita**. Binario nativo, sin WebView embebido ni runtime JavaScript.
- **Cliente HTTP / Datos:** `reqwest` (async) + `serde` + validación estricta en el borde.
- **Persistencia local:** SQLite para la caché de snapshots, el historial corto de métricas y la configuración; llavero del sistema operativo (Secret Service / GNOME Keyring) para el token de DigitalOcean.
- **Distribución objetivo:** binario nativo / RPM para Fedora.

Principio rector: las dependencias se mantienen al mínimo necesario y cada incorporación debe justificarse frente al objetivo de "liviano por diseño". No se introducen runtimes, motores web ni frameworks que contradigan este objetivo.

## 3. Principios arquitectónicos no negociables

### 3.1 Seguridad de credenciales

1. **El token de DigitalOcean se persiste exclusivamente en el llavero del sistema operativo** (Secret Service / GNOME Keyring). Está prohibido persistirlo en texto plano, archivos de configuración, la base SQLite, repositorios, variables de entorno exportadas por la app o logs.
2. **Redacción obligatoria de secretos:** los logs deben ser estructurados y redactar siempre el token y los headers `Authorization` (y cualquier otro secreto). La redacción se implementa de forma centralizada en la capa de logging, no como responsabilidad opcional de cada llamada.
3. No se registran cuerpos completos de requests/responses que puedan contener secretos, tokens, credenciales ni datos sensibles. Los secretos tampoco aparecen en mensajes de error, URLs, query strings, trazas de pánico, telemetría ni capturas.
4. El token solo se envía a la API oficial de DigitalOcean. La UI permite configurarlo y muestra únicamente su estado (configurado / no configurado), nunca su valor.
5. El monitoreo debe poder operar con un token de solo lectura. La creación y eliminación requieren permisos de escritura y deben quedar deshabilitadas si el token configurado no los tiene.
6. Las pruebas y fixtures usan tokens ficticios. Los secretos reales nunca se incluyen en el repositorio ni en artefactos de build.

### 3.2 Seguridad para acciones destructivas y de costo (crear / eliminar)

La aplicación soporta monitoreo (`read`) y ciclo de vida (`write`: crear y eliminar), pero las operaciones mutantes deben estar **desacopladas y protegidas**:

- Las operaciones de escritura se implementan en módulos/acciones separados del flujo de lectura y nunca se ejecutan de forma automática, programada o como efecto secundario de una actualización de datos.
- No se reintentan automáticamente `POST`/`DELETE` ante respuestas ambiguas; primero se reconcilia el estado real del Droplet antes de decidir un reintento. Esto evita duplicar creación o eliminación por reintentos.
- Toda acción mutante requiere una acción explícita del usuario en la UI y queda registrada localmente (fecha, acción, ID/nombre y resultado), sin incluir secretos.

**Eliminar Droplet:**

1. Doble confirmación explícita. La primera es un modal que muestra, como mínimo, **nombre, ID, IP, región y costo mensual estimado** del Droplet, junto con una advertencia de que la acción es irreversible.
2. La segunda confirmación exige que el usuario **tipee el nombre exacto** del Droplet. La acción de eliminar permanece deshabilitada hasta que la coincidencia sea exacta.
3. Solo después de ambas confirmaciones se envía el `DELETE`. La operación debe apuntar al Droplet por su **ID**, no por su nombre.

**Crear Droplet:**

1. La creación se realiza mediante un formulario con los campos necesarios y validación previa.
2. Antes de enviar el `POST`, la UI muestra un **resumen previo con la configuración elegida y el costo mensual estimado**, y exige confirmación explícita del usuario.
3. La UI debe impedir envíos duplicados mientras la petición está en curso.

### 3.3 Contratos y tipado estricto

- Toda respuesta de la API y toda fuente de métricas se valida al entrar al dominio (campos requeridos, tipos, rangos y valores permitidos). Los DTO de la API no se consumen crudos desde la UI.
- Los errores se normalizan y son trazables: categoría (por ejemplo, autenticación, autorización, rate limit, servidor, red, validación, no encontrado), contexto de la operación y causa, sin exponer secretos.
- Los códigos HTTP relevantes se traducen a errores explícitos del dominio; 401/403/429/5xx no se confunden con "sin datos".

### 3.4 Resiliencia y degradación elegante

- Se respetan `Retry-After` y los *rate limits* (HTTP 429). Los reintentos usan backoff exponencial con jitter y un límite máximo; no se reintentan errores de autenticación/autorización ni otros 4xx no transitorios.
- Si falla la telemetría o la red, la UI muestra el **último snapshot cacheado** en SQLite con su **marca de tiempo** y el estado **`STALE`**, sin caídas.
- La UI distingue explícitamente entre datos frescos, `STALE` y ausencia de datos. `STALE` no equivale a "saludable" y un error de autenticación no debe quedar oculto detrás de datos cacheados.
- La caché local es un mecanismo de degradación y lectura, no la fuente de verdad. Debe sobrevivir a reinicios y mantener la información suficiente para mostrar el último estado conocido.

## 4. Reglas de alertas y capacidad

- Los umbrales son configurables y admiten al menos dos severidades: **Warning** y **Critical**.
- Las alertas usan **histéresis**: se activan al cruzar el umbral y no se desactivan por un pico transitorio; se liberan solo cuando la métrica vuelve a un umbral de recuperación definido (o tras la ventana/duración configurada). El objetivo es evitar parpadeo por fluctuaciones momentáneas.
- Cada alerta debe mostrar, como mínimo:
  - la métrica disparada;
  - la ventana/duración del incumplimiento;
  - el valor actual frente al umbral;
  - una acción sugerida.
- La falta de telemetría se representa como estado desconocido, nunca como estado saludable.
- Las acciones sugeridas son informativas: ninguna alerta ejecuta por sí sola una acción destructiva o de costo.

## 5. Gobernanza y arquitectura

### 5.1 Capas

- El código se organiza en capas separadas: `api_client`, `metrics`, `alerting` y `storage`, desacopladas de la UI GTK4.
- La UI consume modelos de vista/casos de uso; no realiza peticiones HTTP ni consultas SQL directamente. Ninguna capa de negocio depende de GTK4.
- La dirección de dependencias debe preservar la separación: UI → dominio/casos de uso → puertos implementados por las capas de infraestructura.

### 5.2 Pull Requests y calidad

- Todo cambio entra a `main` mediante un **Pull Request** desde una rama de feature (por ejemplo, prefijos `feat/`, `fix/`, `chore/`).
- Cada PR debe ser acotado y declarar **criterios de aceptación verificables**.
- Cada PR debe incluir pruebas unitarias para los parsers, las reglas de alerta y las validaciones que introduce; en particular, el MVP debe cubrir serialización, cálculo de costos/backups, motor de alertas y validaciones de creación/eliminación.
- Cero `unsafe` sin justificación documentada en el PR y en el código.
- No se incluyen secretos reales en PRs, pruebas, fixtures ni logs de CI.
- El PR debe estar listo para revisión y el merge es **manual**. No se utiliza auto-merge.
- Solo `acamposve` aprueba y hace merge a `main`. El agente (DeepSeek) nunca aprueba ni hace merge.

### 5.3 Protección de la rama `main`

`main` debe estar protegida en GitHub con reglas activas que garanticen:

- prohibición de pushes directos;
- entrada obligatoria mediante Pull Request;
- PR listo para revisión y merge manual;
- prohibición de force-push y de borrar `main`;
- bypass habilitado únicamente para el rol `Repository admin` (hoy corresponde solo a `acamposve`) y limitado a operaciones de Pull Request; los pushes directos no están permitidos ni por esa vía;
- **0 aprobaciones obligatorias** mientras `acamposve` sea el único mantenedor/revisor. Esta configuración es deliberada: GitHub no permite que el autor apruebe su propio PR y los PRs son abiertos por el agente con la sesión de `acamposve`. La revisión manual y el merge manual siguen siendo obligatorios y responsabilidad exclusiva de `acamposve`. Si se incorpora otro revisor, se exigirá al menos una aprobación.

Estas reglas son obligatorias, no una convención opcional. Si la configuración del plan de GitHub impide aplicarlas, el propietario debe resolverlo (por ejemplo, activando un plan compatible o autorizando explícitamente un cambio de visibilidad del repositorio) antes de operar con cambios. El agente no debe compensar la falta de protección con pushes directos a `main`.

### 5.4 Operaciones de Git

- DeepSeek ejecuta todas las operaciones de Git necesarias para el flujo: crear ramas de feature, hacer commits, hacer push de esas ramas y abrir Pull Requests hacia `main`.
- DeepSeek **nunca hace merge a `main`**, nunca aprueba PRs, nunca hace force-push y nunca borra `main`. El merge es responsabilidad exclusiva de `acamposve`.
- Después del commit inicial de bootstrap, todo cambio se realiza en una rama de feature y requiere PR. No se continúa implementando sobre una base cuyo PR aún no fue aprobado.

## 6. Definición de "Done" para el MVP

El MVP se considera terminado cuando:

- compila limpio en Fedora;
- maneja 401/403/429/5xx y el modo `STALE` sin caídas;
- incluye pruebas unitarias para serialización, cálculo de costos/backups, motor de alertas y validaciones de creación/eliminación.

## 7. Vigencia y control de cambios

- Este documento es vinculante para el desarrollo del proyecto.
- Cualquier modificación requiere un Pull Request, revisión y merge manual por parte de `acamposve`.
- El inicio del desarrollo de la aplicación requiere la aprobación y el merge de este documento.

| Versión | Fecha | Cambio |
| --- | --- | --- |
| 1.0 | 2026-12-26 | Versión inicial propuesta. |

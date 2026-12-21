# Contratos *Vendored* `api-v1`

**Estado:** Exportado y vendoreado desde `magatzem-api` (`contractVersion 1.0.0`, Fase 2 completa)  
**Propiedad autoritativa:** repositorio hermano `magatzem-api` (`cmd/export-contracts`)  
**Referencias:** [docs/README.md](../../docs/README.md), [docs/api-v1.md](../../docs/api-v1.md), [AGENTS.md](../../AGENTS.md)

## Artefactos *Vendored*

- `openapi.json` — Especificación OpenAPI 3.1.0 de todas las rutas, parámetros y esquemas REST/Sync v1.
- `schemas.json` — Definiciones JSON Schema (`$defs`) de DTOs, enums, `DecimalCoord`, analítica, RBAC, Media y recibos.
- `error-codes.json` — Catálogo de `ErrorCode` HTTP/Sync (`12` códigos + fallback `INTERNAL_ERROR`).
- `sync-operations.json` — Límites de lote y catálogo de las `26` acciones de sincronización (`21` acciones offline batch Fase 1 + Fase 2, incluyendo `CreateCategory` y `UpdateCategory`, y `5` acciones `online_only`).

## Frontera de Propiedad (Sin Monorepo)

1. **`magatzem-api` es el único productor autoritativo** de `contracts/api-v1/` (especificación OpenAPI `openapi.json` y esquemas JSON de DTOs, códigos `ApiErrorCode` y acciones de sincronización).
2. **`magatzem` consume aquí una copia fijada (*vendored*)** exportada por `magatzem-api`. No edites manualmente ni inventes esquemas del backend dentro de este directorio.
3. Cuando `magatzem-api` ejecute `go run ./cmd/export-contracts` y publique los artefactos en `contracts/api-v1/`:
   - Copia aquí los archivos exportados sin modificarlos (`openapi.json`, `schemas.json`, `error-codes.json`, `sync-operations.json`).
   - Ejecuta la prueba de conformidad en `magatzem-sync` bajo entorno MSVC:

```powershell
cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync contract_check --locked'
```

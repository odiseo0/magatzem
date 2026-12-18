# Contratos *Vendored* `api-v1`

**Estado:** Pendiente de exportación inicial desde `magatzem-api`  
**Propiedad autoritativa:** repositorio hermano `magatzem-api` (`cmd/export-contracts`)  
**Referencias:** [docs/README.md](../../docs/README.md), [docs/api-v1.md](../../docs/api-v1.md), [AGENTS.md](../../AGENTS.md)

## Frontera de Propiedad (Sin Monorepo)

1. **`magatzem-api` es el único productor autoritativo** de `contracts/api-v1/` (especificación OpenAPI `openapi.json` y esquemas JSON de DTOs, códigos `ApiErrorCode` y acciones de sincronización).
2. **`magatzem` consume aquí una copia fijada (*vendored*)** exportada por `magatzem-api`. No edites manualmente ni inventes esquemas del backend dentro de este directorio.
3. Cuando `magatzem-api` ejecute `go run ./cmd/export-contracts` y publique los artefactos en `contracts/api-v1/`:
   - Copia aquí los archivos exportados sin modificarlos (`openapi.json` y esquemas asociados).
   - Ejecuta la prueba de conformidad en `magatzem-sync` bajo entorno MSVC:

```powershell
cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync contract_check --locked'
```

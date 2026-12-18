# Documentación de `magatzem`

**Fecha:** 2026-12-17  
**Estado:** Especificación base v1 (previa a implementación)  
**Ámbito:** Plataforma ligera de gestión de inventarios y almacenes para PyMEs, diseñada para operar sin fricción en escritorio/móvil (*offline-first*) y con integración abierta para captura RFID y aplicaciones externas.

---

## Arquitectura de Dos Repositorios (Sin Monorepo)

El sistema se divide en **dos repositorios independientes** desacoplados por contratos versionados (`contracts/api-v1/`):

| Repositorio | Responsabilidad | Stack principal |
| :--- | :--- | :--- |
| **`magatzem`** *(este repositorio)* | Aplicación nativa de **Escritorio y Móvil** enfocada en los 4 momentos reales de almacén, conteos rápidos, recepción a ciegas, tablero de KPIs y operación *offline-first*. | **Rust + GPUI + SQLite** |
| **`magatzem-api`** *(repositorio hermano)* | **API REST** autoritativa, motor transaccional de Kardex/FEFO, analítica ABC/ROP/EOQ/KPIs, sincronización incremental, ingesta RFID externa y emisión de URLs prefirmadas para archivos. | **Go (`net/http` stdlib) + PostgreSQL + Garage (S3)** |

---

## Índice de Documentos

| Documento | Propósito |
| :--- | :--- |
| [investigacion-inicial.md](investigacion-inicial.md) | **Fuente de verdad funcional:** diagnóstico PyME, 20 fuentes NotebookLM, comparativa de mercado, aprendizajes de Nightingale, adopción progresiva, soporte RFID y referencia conceptual de datos. |
| [architecture.md](architecture.md) | **Arquitectura técnica:** fronteras entre repositorios, crates de Rust/GPUI, estructura hexagonal en Go `net/http`, flujo de medios con Garage, ingesta RFID externa, sincronización *offline-first* y modelo RBAC. |
| [database-schema.md](database-schema.md) | **Esquema físico de datos:** tablas, claves compuestas, `CHECK`s, índices y trigger de Kardex inmutable en PostgreSQL; derivación analítica (ABC, ROP/EOQ y 4 KPIs); y proyección/outbox en SQLite local. |
| [api-v1.md](api-v1.md) | **Contrato HTTP v1 y Sync:** endpoints REST `/v1`, códigos de error, flujo presigned con Garage, ingesta de sesiones RFID (`POST /v1/rfid/scan-sessions`), recepción a ciegas, analítica y operaciones *offline* vs. *online-only*. |

---

## Propiedad y Gobernanza de Contratos (`contracts/api-v1/`)

1. **`magatzem-api` es el productor autoritativo** del paquete `contracts/api-v1/` (especificación OpenAPI, esquemas de modelos públicos, catálogo de operaciones de sincronización y códigos de error).
2. **`magatzem` consume una copia fijada (*vendored*)** de `contracts/api-v1/` dentro de su árbol de código y la valida en compilación y pruebas mediante tests de contrato en Rust (`magatzem-core` / `magatzem-sync`).
3. Ningún cambio en rutas, enums, payloads de sincronización o reglas de validación se implementa en código sin actualizar primero la documentación correspondiente y exportar/verificar el paquete de contratos.

---

## Gobernanza y Guías de Trabajo

* **Guía principal del agente e invariantes:** [AGENTS.md](../AGENTS.md)
* **Planificación y nomenclatura de tareas (`P-YYYYMMDD-NN-slug`):** [tasks/README.md](../tasks/README.md)
* **Skills operativas del workspace:** [.agents/skills/](../.agents/skills/) (`gpui-rust`, `laws-of-ux`, `planning-task-breakdown`, `minimal-code`, `docs-first-framework-code`, `code-review`).

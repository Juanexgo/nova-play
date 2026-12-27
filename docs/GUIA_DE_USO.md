# Guía de instalación y uso

NOVA PLAY es una aplicación local para explorar la compatibilidad de juegos de Windows en macOS. La interfaz está en inglés. Esta guía corresponde a la versión 0.5.0.

## Requisitos

- macOS 14 o posterior, con Apple Silicon como plataforma principal.
- Xcode con Swift 6 y las herramientas de línea de comandos.
- Rust y Cargo, disponibles desde https://rustup.rs.
- Para ejecutar juegos, un runtime compatible instalado por separado, como Wine o CrossOver.

## Compilar y abrir

Desde la raíz del repositorio:

```bash
cargo build -p nova-core
cd apps/macos/NovaPlayApp
swift build
NOVA_CORE_PATH="$PWD/../../../target/debug/nova-core" swift run
```

Si Cargo no está en tu PATH, carga primero `~/.cargo/env` si existe. La variable NOVA_CORE_PATH señala el ejecutable compilado del núcleo.

## Primer uso

1. En **Game Library**, pulsa **Scan Folder...** y elige una carpeta que contenga juegos de Windows.
2. Selecciona un juego para consultar sus datos y las opciones disponibles.
3. En **Runtimes**, pulsa **Discover Runtimes** para detectar instalaciones existentes.
4. En la ficha del juego, elige el ejecutable del runtime y pulsa **Launch with runtime**. Consulta el estado con **Refresh launches**. Puedes detener un proceso activo desde su registro.
5. Consulta **Reports** para revisar los informes disponibles. Un informe por sí solo no garantiza que un juego funcione.

Los lanzamientos utilizan un prefijo por juego. La compatibilidad real depende del juego, el runtime y el equipo.

## Comparar rendimiento

En **AutoLab**, crea un experimento y agrega resultados medidos. Durante un experimento activo puedes importar un CSV de tiempos de fotograma compatible, como PresentMon o un CSV con la columna `frame_time_ms`. NOVA calcula estadísticas a partir del archivo importado. La captura de fotogramas se realiza con herramientas externas.

En **Autopilot**, consulta propuestas basadas en informes y resultados guardados. Las propuestas se registran localmente y requieren revisión.

## Inteligencia y perfiles

**Intelligence** permite consultar explicaciones basadas en evidencia guardada. El proveedor local determinista funciona por defecto. La configuración opcional de un modelo local se describe en el README.

En **Network** puedes exportar un pasaporte de compatibilidad de un informe vinculado a un juego e importar pasaportes o perfiles mediante archivos JSON. Los datos se conservan localmente.

## Verificación del proyecto

Desde la raíz del repositorio:

```bash
cargo test --workspace
cargo build -p nova-core -p nova-network
python3 scripts/verify_autolab_e2e.py
python3 scripts/verify_intelligence_e2e.py
python3 scripts/verify_network_e2e.py
python3 scripts/verify_launch_e2e.py
```

Las pruebas de lanzamiento incluidas usan un runtime simulado. Para probar un juego real necesitas una instalación compatible.

## Solución de problemas

- Si la app no encuentra el núcleo, vuelve a compilarlo y comprueba la ruta de NOVA_CORE_PATH.
- Si no aparecen juegos, comprueba que la carpeta seleccionada contiene archivos .exe.
- Si no aparece ningún runtime, comprueba su instalación y vuelve a ejecutar Discover Runtimes.
- Si falla un lanzamiento, consulta el estado y los registros mostrados en la ficha del juego.

## Estructura

El núcleo y las bibliotecas están en `crates/`, la interfaz SwiftUI en `apps/macos/`, las pruebas de integración en `scripts/` y las decisiones de arquitectura en `docs/adr/`. Consulta el README para detalles adicionales.

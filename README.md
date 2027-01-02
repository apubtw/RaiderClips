# RaiderClips

Clipper local para Windows. Graba en segundo plano y guarda los últimos segundos al pulsar una tecla. No usa cuenta y no depende de otra app. Solo consulta internet si se pulsa Buscar actualizaciones.

Este repositorio es público: https://github.com/apubtw/RaiderClips

## Uso

1. Abrir `RaiderClips.exe`. Queda un icono junto al reloj y se abre la ventana de ajustes. Si ya hay una instancia, se reutiliza ese proceso. Con **Iniciar con Windows**, el arranque queda solo en la bandeja.
2. Jugar o usar el PC.
3. `Ctrl+F10` guarda el replay (60 segundos por defecto). Al guardar suena un bip suave y no aparece nada en pantalla.
4. `Ctrl+F9` inicia o detiene una grabación larga.
5. `Ctrl+F7` deja en el portapapeles una copia de menos de 20 MB para pegar en Discord con `Ctrl+V`.
6. `Ctrl+F8` pausa o reanuda la captura.

Clic izquierdo en el icono abre ajustes: grabación, clips, sonido, atajos y app. Clic derecho abre el menú. Los clips quedan en `%LOCALAPPDATA%\RaiderClips\Clips`.

Guardar aplica los ajustes y deja la ventana abierta. Cancelar o la X cierran solo la ventana de ajustes. RaiderClips sigue en la bandeja. Para salir del proceso: clic derecho en el icono y Salir.

En cada clip, Ver abre el editor: se reproduce ese archivo, se marca inicio y fin, y Guardar recorte reemplaza el mismo clip. El icono de carpeta lo muestra en el Explorador. Borrar elimina el archivo, y también la copia `Discord.mp4` si existe.

El micrófono se puede mezclar con el audio del sistema. En Sonido se ajusta el volumen de la voz y Probar captura unos segundos para escucharlos. No hay aislamiento del audio de un juego o proceso: se captura el audio de salida de Windows.

## Instalación en otro PC

1. Instalar [Rust](https://rustup.rs) y Visual Studio Build Tools con el workload de C++.
2. Confirmar que WebView2 Runtime está instalado. En Windows 10/11 actualizado suele venir con Edge.
3. Clonar este repo.
4. Compilar:

```
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

5. Ejecutar `dist\RaiderClips-Setup.exe`. Instala en `%LOCALAPPDATA%\Programs\RaiderClips`, crea accesos directos y un desinstalador en Configuración de Windows.

Instalación silenciosa:

```
dist\RaiderClips-Setup.exe /S
```

Los datos quedan en `%LOCALAPPDATA%\RaiderClips` (`config.txt`, `log.txt`, `Clips`).

## Compilar sin instalador

```
cargo build --release --bin RaiderClips
```

El ejecutable queda en `target\release\RaiderClips.exe`.

## Si algo falla

- Revisar `%LOCALAPPDATA%\RaiderClips\log.txt`.
- Si la ventana de ajustes no abre, instalar WebView2 Runtime.
- Si un atajo no responde, puede estar ocupado por otra app.
- El agente puede editar el código de este repo, recompilar con `build.ps1` y reinstalar con `RaiderClips-Setup.exe /S`.

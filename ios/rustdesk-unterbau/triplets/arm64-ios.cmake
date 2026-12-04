# Wie vcpkgs arm64-ios, dazu das Mindestziel iOS 17 (bauen.sh). Es steht hier und
# nicht in IPHONEOS_DEPLOYMENT_TARGET: die Umgebungsvariable machte auch vcpkgs
# Hilfswerkzeuge für den Mac (pkgconf …) zu iOS-Programmen, die der Mac beendet.
set(VCPKG_TARGET_ARCHITECTURE arm64)
set(VCPKG_CRT_LINKAGE dynamic)
set(VCPKG_LIBRARY_LINKAGE static)
set(VCPKG_CMAKE_SYSTEM_NAME iOS)
set(VCPKG_OSX_DEPLOYMENT_TARGET 17.0)

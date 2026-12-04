@echo off
rem Builds the finished program and the setup that carries it.
rem The result is dist\Remotes-Commander-Setup.exe
rem pushd also works when this folder is on a network share.
pushd "%~dp0" || exit /b 1
cargo build --release || goto :fail
cargo build --release --manifest-path installer\Cargo.toml --target-dir target || goto :fail
if not exist dist mkdir dist
copy /y "target\release\Remotes-Commander-Setup.exe" "dist\Remotes-Commander-Setup.exe" >nul || goto :fail
copy /y "README.txt" "dist\LIESMICH.txt" >nul || goto :fail
echo Fertig: dist\Remotes-Commander-Setup.exe
popd
exit /b 0
:fail
popd
exit /b 1

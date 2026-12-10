@echo off
setlocal EnableExtensions EnableDelayedExpansion
cd /d "%~dp0"

rem Usage: build.bat [msvc^|gnu]
rem   No argument picks MSVC when both its toolchain and linker are available,
rem   otherwise GNU when available.
set "FORCE=%~1"
if /I "%FORCE%"=="auto" set "FORCE="
if /I not "%FORCE%"=="" if /I not "%FORCE%"=="msvc" if /I not "%FORCE%"=="gnu" (
    echo Usage: build.bat [msvc^|gnu]
    exit /b 2
)

echo === Upgradium release build ===
echo.

where cargo >nul 2>nul
if errorlevel 1 (
    echo [error] cargo was not found on PATH.
    echo Install Rust from https://rustup.rs/ and try again.
    exit /b 1
)

set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
set "HAVE_RUSTUP=0"
where rustup >nul 2>nul && set "HAVE_RUSTUP=1"

set "MSVC_TOOLCHAIN="
set "GNU_TOOLCHAIN="

if "%HAVE_RUSTUP%"=="1" (
    rustup toolchain list 2>nul | findstr /i /c:"stable-x86_64-pc-windows-msvc" >nul && set "MSVC_TOOLCHAIN=stable-x86_64-pc-windows-msvc"
    rustup toolchain list 2>nul | findstr /i /c:"stable-x86_64-pc-windows-gnu" >nul && set "GNU_TOOLCHAIN=stable-x86_64-pc-windows-gnu"

    if not defined MSVC_TOOLCHAIN (
        for /f "tokens=1" %%T in ('rustup toolchain list 2^>nul ^| findstr /i /c:"-pc-windows-msvc"') do (
            if not defined MSVC_TOOLCHAIN set "MSVC_TOOLCHAIN=%%T"
        )
    )
    if not defined GNU_TOOLCHAIN (
        for /f "tokens=1" %%T in ('rustup toolchain list 2^>nul ^| findstr /i /c:"-pc-windows-gnu"') do (
            if not defined GNU_TOOLCHAIN set "GNU_TOOLCHAIN=%%T"
        )
    )
)

rem --- Find an MSVC linker, either already on PATH or via Visual Studio's vcvars64.
set "MSVC_READY=0"
where link.exe >nul 2>nul
if not errorlevel 1 set "MSVC_READY=1"

if "%MSVC_READY%"=="0" if exist "!VSWHERE!" (
    set "VSINSTALL="
    for /f "usebackq delims=" %%I in (`"!VSWHERE!" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2^>nul`) do (
        set "VSINSTALL=%%I"
    )
    if defined VSINSTALL if exist "!VSINSTALL!\VC\Auxiliary\Build\vcvars64.bat" (
        echo Setting up the Visual Studio build environment...
        call "!VSINSTALL!\VC\Auxiliary\Build\vcvars64.bat" >nul
        where link.exe >nul 2>nul && set "MSVC_READY=1"
    )
)

rem --- Find the GNU linker.
set "GNU_LINKER="
for /f "delims=" %%G in ('where gcc.exe 2^>nul') do (
    if not defined GNU_LINKER set "GNU_LINKER=%%G"
)
if not defined GNU_LINKER for /f "delims=" %%G in ('where x86_64-w64-mingw32-gcc.exe 2^>nul') do (
    set "GNU_LINKER=%%G"
)

if "%HAVE_RUSTUP%"=="0" (
    echo [warn] rustup was not found; using cargo's default toolchain.
    goto :build_default
)

if /I "%FORCE%"=="msvc" goto :pick_msvc
if /I "%FORCE%"=="gnu" goto :pick_gnu

if defined MSVC_TOOLCHAIN if "%MSVC_READY%"=="1" goto :build_msvc
if defined GNU_TOOLCHAIN goto :pick_gnu

if defined MSVC_TOOLCHAIN (
    echo [error] An MSVC Rust toolchain is installed, but no MSVC linker was found.
    echo         Install "Desktop development with C++" in Visual Studio Build Tools,
    echo         or install the GNU toolchain:
    echo             rustup toolchain install stable-x86_64-pc-windows-gnu
    exit /b 1
)

echo [error] No usable Rust toolchain found for Windows.
echo         Install one of:
echo             rustup toolchain install stable-x86_64-pc-windows-msvc
echo             rustup toolchain install stable-x86_64-pc-windows-gnu
exit /b 1

:pick_msvc
if not defined MSVC_TOOLCHAIN (
    echo [error] The MSVC toolchain is not installed.
    echo         Run: rustup toolchain install stable-x86_64-pc-windows-msvc
    exit /b 1
)
if "%MSVC_READY%"=="0" (
    echo [error] link.exe was not found. Install the Visual Studio C++ build tools,
    echo         or run this script from a Developer Command Prompt.
    exit /b 1
)
goto :build_msvc

:pick_gnu
if not defined GNU_TOOLCHAIN (
    echo [error] The GNU toolchain is not installed.
    echo         Run: rustup toolchain install stable-x86_64-pc-windows-gnu
    exit /b 1
)
if not defined GNU_LINKER (
    echo [error] gcc.exe ^(MinGW-w64^) was not found on PATH.
    echo         Install MinGW-w64 and make sure gcc.exe is available.
    exit /b 1
)
goto :build_gnu

:build_msvc
echo Toolchain: %MSVC_TOOLCHAIN% ^(MSVC^)
set "BUILD_CMD=cargo +%MSVC_TOOLCHAIN% build --release --locked"
goto :run_build

:build_gnu
echo Toolchain: %GNU_TOOLCHAIN% ^(GNU^)
echo Linker:    %GNU_LINKER%
set "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=%GNU_LINKER%"
set "BUILD_CMD=cargo +%GNU_TOOLCHAIN% build --release --locked"
goto :run_build

:build_default
set "BUILD_CMD=cargo build --release --locked"
goto :run_build

:run_build
echo Command:   %BUILD_CMD%
echo.
call %BUILD_CMD%
if errorlevel 1 (
    echo.
    echo [error] Build failed.
    exit /b 1
)

echo.
echo Build complete:
echo   %CD%\target\release\upgradium.exe
for %%F in ("target\release\upgradium.exe") do echo   Size: %%~zF bytes
exit /b 0

@echo off
cd /d "%~dp0"
cargo run --locked --release --quiet --package tools -- package
exit /b %errorlevel%

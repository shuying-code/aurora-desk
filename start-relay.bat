@echo off
setlocal

set AURORA_BIND=127.0.0.1:8765
set AURORA_MAX_ROOMS=512
set AURORA_ADMIN_USERNAME=admin
set AURORA_TRUST_PROXY=0
set RUST_LOG=aurora_relay=info,warn

echo ================================
echo   Aurora Desk Relay
echo ================================
echo.
echo   默认管理员账号: admin
echo   默认管理员密码: aurora-admin
echo   (首次登录后强制修改密码)
echo.
echo   管理台: http://127.0.0.1:8765/admin
echo   浏览器: http://127.0.0.1:8765/app
echo   状态页: http://127.0.0.1:8765/api/status
echo.
echo   启动中...
echo.

cd /d "%~dp0"
.\aurora-relay.exe

endlocal

const { localBuildPath } = require("./local-build-paths.cjs");
// Historical source assertions only. Never download implicitly.
const {spawnSync}=require('node:child_process'),fs=require('node:fs');
const cache=localBuildPath('meldry-visual-20261025/padmin');const cli=cache+'/runtime/node_modules/@playwright/test/cli.js';
const report=process.argv.includes('show-report');console.log('Historical source baseline. Use npm test / npm run test:real for current Glory acceptance.');
const r=spawnSync(process.execPath,[cli,...(report?process.argv.slice(2):['test',...process.argv.slice(2)])],{stdio:'inherit',windowsHide:true,env:{...process.env,PLAYWRIGHT_BROWSERS_PATH:cache+'/browsers',npm_config_cache:cache+'/npm-cache'}});process.exitCode=r.status??1;

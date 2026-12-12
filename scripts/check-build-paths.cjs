const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const path = require('node:path');
const { localBuildPath } = require('./local-build-paths.cjs');
const cwd = path.resolve(__dirname, '..');
const prefix = 'meldry-visual-20261025/padmin';
const target = JSON.parse(execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'],
    { cwd, encoding: 'utf8' })).target_directory;
for (const root of [null, path.join(target, 'example build')]) {
  if (root) process.env.PADMIN_BUILD_ROOT = root;
  else delete process.env.PADMIN_BUILD_ROOT;
  const expected = root || path.join(target, 'verification', prefix);
  const python = execFileSync(process.env.PYTHON || 'python', ['-B', path.join(__dirname, 'local_build_paths.py')],
    { cwd: __dirname, encoding: 'utf8' }).trim();
  assert.equal(python, expected);
  assert.equal(localBuildPath(prefix), expected);
  assert.equal(localBuildPath(prefix + '/dist'), path.join(expected, 'dist'));
}

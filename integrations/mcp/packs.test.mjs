import test from 'node:test';
import assert from 'node:assert/strict';
import { validatePack, dryRunPack, reviewPack, PACK_FORMAT } from './packs.mjs';

const manifest = (kind, payload, permission) => ({
  format: PACK_FORMAT, id: 'demo.pack', name: 'Demo', version: '1.0.0',
  compatibility: { min: '0.4.0', maxExclusive: '1.0.0' },
  kind, permissions: [permission], payload,
});
const theme = () => manifest('theme', { mode: 'dark', tokens: { background: '#141820', accent: '#ffcc33' } }, 'theme:preview');
const transformation = () => manifest('text-transform', { operations: ['trim', 'normalize-newlines', 'uppercase'] }, 'text:transform');
const rulePack = () => manifest('category-rules', { rules: [
  { name: 'Issue', match: 'literal', pattern: 'ISSUE-', group: 'Tickets' },
  { name: 'ID', match: 'regex', pattern: '^ID-[0-9]+$', group: 'IDs' },
] }, 'rules:preview');
const workflow = () => manifest('workflow', { steps: [
  { kind: 'text-transform', operations: ['trim'] },
  { kind: 'prompt-template', template: 'Summarize the chosen sample.' },
] }, 'workflow:preview');

test('roundtrip validates each kind, derives unique declared permission and pins compatibility', () => {
  for (const make of [theme, transformation, rulePack, workflow]) {
    const value = make();
    assert.deepEqual(validatePack(JSON.stringify(value), { appVersion: '0.4.2' }), value);
    assert.throws(() => validatePack(value, { appVersion: '1.0.0' }), /compatib/i);
    assert.throws(() => validatePack(value, { appVersion: '0.3.2' }), /compatib/i);
    assert.throws(() => validatePack({ ...value, permissions: ['network:access'] }), /permission/i);
  }
});

test('reject unknown fields, unsafe IDs, unbounded input and executable code', () => {
  assert.throws(() => validatePack({ ...theme(), entrypoint: 'plugin.js' }), /field/i);
  assert.throws(() => validatePack({ ...theme(), id: '../escape' }), /id/i);
  assert.throws(() => validatePack({ ...theme(), version: '1.0.0.1' }), /version/i);
  assert.throws(() => validatePack(' '.repeat(65537)), /size/i);
  assert.throws(() => validatePack(JSON.parse('{"format":"paste3000.pack.v1","__proto__":{"network":true}}')), /field/i);
  assert.throws(() => validatePack(manifest('javascript', { source: 'eval("x")' }, 'script:run')), /kind/i);
});

test('theme packs allow known color tokens only; disallow remote URL, CSS injection and unknown names', () => {
  assert.throws(() => validatePack(manifest('theme', { mode: 'dark', tokens: { accent: 'url(https://example.invalid/x)' } }, 'theme:preview')), /color/i);
  assert.throws(() => validatePack(manifest('theme', { mode: 'both', tokens: { unknown: '#fff' } }, 'theme:preview')), /token/i);
  assert.throws(() => validatePack(manifest('theme', { mode: 'both', tokens: { accent: '#abc;display:none' } }, 'theme:preview')), /color/i);
});

test('text transformation dry-run is deterministic and only operates on caller supplied synthetic text', () => {
  const pack = transformation();
  const result = dryRunPack(pack, { text: '  foo\r\nbar  ' }, { appVersion: '0.4.0' });
  assert.equal(result.output, 'FOO\nBAR');
  assert.equal(result.reviewRequired, true);
  assert.equal(result.applied, false);
  assert.throws(() => dryRunPack(pack, { text: 'x'.repeat(65537) }), /size/i);
  assert.throws(() => dryRunPack(pack, { path: 'secret.txt' }), /field/i);
  assert.throws(() => validatePack(manifest('text-transform', { operations: ['eval'] }, 'text:transform')), /operation/i);
});

test('rule preview is bounded and pure; regex drafts explicitly defer to Rust instead of executing JS regex', () => {
  const result = dryRunPack(rulePack(), { text: 'ISSUE-123' });
  assert.deepEqual(result.matches, [{ index: 0, group: 'Tickets' }]);
  assert.deepEqual(result.requiresNativeValidation, [1]);
  assert.equal(result.applied, false);
  assert.throws(() => validatePack(manifest('category-rules',{rules:[{name:'x', match:'regex',pattern:'x'.repeat(4097),group:'x'}]},'rules:preview')),/size/i);
});

test('workflow previews deterministic transforms without running model or interpreting template', () => {
  const result = dryRunPack(workflow(), { text: '  example  ' });
  assert.equal(result.output, 'example');
  assert.equal(result.promptStepsSkipped, 1);
  assert.equal(result.applied, false);
  assert.throws(() => validatePack(manifest('workflow', { steps: [{kind:'command', command:'anything'}] }, 'workflow:preview')), /kind/i);
});

test('review defines rollback snapshot precondition but performs no installation', () => {
  assert.equal(reviewPack(theme()).reviewRequired, true);
  assert.equal(reviewPack(theme()).action, 'install');
  const prior = { ...theme(), version: '0.9.0' };
  const review = reviewPack(theme(), { installedPack: prior });
  assert.equal(review.action, 'update');
  assert.deepEqual(review.rollbackPack, prior);
  assert.equal(review.applied, false);
  assert.throws(() => reviewPack(theme(), { installedPack: { ...prior, version:'2.0.0' } }), /version/i);
  assert.throws(() => reviewPack(theme(), { installedPack: { ...prior, id:'other' } }), /id/i);
});
test('reject accessors, sparse lists, trailing line terminators and same-version updates', () => {
  const value = theme();
  Object.defineProperty(value, 'name', { get() { throw Error('getter must not run'); }, enumerable: true });
  assert.throws(() => validatePack(value), /field/i);
  assert.throws(() => validatePack({ ...theme(), permissions: new Array(1) }), /list/i);
  assert.throws(() => validatePack({ ...theme(), id:'demo\n' }), /id/i);
  assert.throws(() => validatePack({ ...theme(), version:'1.0.0\n' }), /version/i);
  assert.throws(() => reviewPack(theme(), { installedPack:theme() }), /version/i);
  assert.throws(() => validatePack(manifest('theme',{mode:'light',tokens:{accent:'#abc\n'}},'theme:preview')), /color/i);
});
test('bounds canonical manifest and any output expansion', () => {
  const largeWorkflow = manifest('workflow', { steps:Array.from({length:16}, () => ({
    kind:'prompt-template', template:'a'.repeat(4096),
  })) }, 'workflow:preview');
  assert.throws(() => validatePack(largeWorkflow), /size/i);
  const p = manifest('text-transform', { operations:['uppercase'] }, 'text:transform');
  const sample = '\uFB03'.repeat(5000);
  assert.equal(dryRunPack(p, {text:sample}).output.length, 15000);
  const expanding = '\u0390'.repeat(8192);
  assert.throws(() => dryRunPack(p, {text:expanding}), /size/i);
});
test('regex drafts are never interpreted by the JavaScript engine even for pathological samples', () => {
  const pack = manifest('category-rules', {rules:[{name:'Untrusted',match:'regex',pattern:'(a+)+$',group:'Example'}]}, 'rules:preview');
  const result = dryRunPack(pack, { text:'a'.repeat(10000) + '!' });
  assert.deepEqual(result.requiresNativeValidation,[0]);
  assert.deepEqual(result.matches,[]);
});
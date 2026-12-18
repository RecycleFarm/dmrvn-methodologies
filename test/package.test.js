'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const { compile, verifyPackage, hashJson, buildPackage } = require('../scripts/package');
const { ethers } = require('ethers');
const dir = path.join(__dirname, '../methodologies/tumbler/2001-v3');
test('v3 source is deterministic and calculates all boundary vectors', async () => {
  const source = await fs.readFile(path.join(dir, 'methodology.wat'), 'utf8');
  const bytes = await compile(source);
  assert.deepEqual(bytes, await compile(source));
  const policy = { testOnly: true };
  const definition = JSON.parse(await fs.readFile(path.join(dir, 'definition.json'), 'utf8'));
  const manifest = { ...definition, wasmHash: ethers.utils.keccak256(bytes), devicePolicyHash: hashJson(policy) };
  const vectors = JSON.parse(await fs.readFile(path.join(dir, 'vectors.json'), 'utf8'));
  assert.equal((await verifyPackage({ manifest, wasmBytes: bytes, policy, vectors })).vectors, 6);
  await assert.rejects(verifyPackage({ manifest, wasmBytes: Buffer.from([0]), policy, vectors }), /Invalid|hash/);
  await assert.rejects(verifyPackage({ manifest, wasmBytes: bytes, policy: {}, vectors }), /Policy hash/);
  await assert.rejects(verifyPackage({ manifest, wasmBytes: bytes, policy, vectors: [{ inputs: { waterIntakeMl: 850 }, expected: 24 }] }), /Vector mismatch/);
});
test('hash uses sorted JSON and rejects ambiguous values', () => {
  assert.equal(hashJson({ b: 2, a: 1 }), hashJson({ a: 1, b: 2 }));
  for (const bad of [undefined, NaN, -0, { n: undefined }, '\ud800']) assert.throws(() => hashJson(bad));
});
test('v10 schema removes requestedAmountsMl and exposes verified signed-item vectors', async () => {
  const v10 = path.join(__dirname, '../methodologies/tumbler/2001-v10');
  const [definition, policy, vectors] = await Promise.all([
    fs.readFile(path.join(v10, 'definition.json'), 'utf8').then(JSON.parse),
    fs.readFile(path.join(v10, 'device-policy.json'), 'utf8').then(JSON.parse),
    fs.readFile(path.join(v10, 'vectors.json'), 'utf8').then(JSON.parse),
  ]);
  assert.equal(definition.methodology.version, 10);
  assert.deepEqual(definition.inputSchema.required, ['certificateDerBase64', 'items']);
  assert.equal(Object.hasOwn(definition.inputSchema.properties, 'requestedAmountsMl'), false);
  assert.deepEqual(policy.models, [{ model: 'RF-ST-FL-002', capHeightMm: 37, conversionDistance: 160,
    maxAcceptedDistance: 200, conversionWaterMl: 500, maxWaterMl: 500 }]);
  assert(vectors.every(vector => !Object.hasOwn(vector.inputs, 'requestedAmountsMl')));
  assert.equal(vectors[0].expectedOutputs.outputs.methodology.verifiedWaterMl, 393);
  assert.equal(vectors[0].expectedOutputs.outputs.carbonReducedMgCO2e, '39300');
  assert.equal(vectors[1].inputs.items[1].payload.distance, 200);
  assert.equal(vectors[1].expectedOutputs.outputs.methodology.verifiedWaterMl, 500);
  assert.equal(vectors[2].inputs.items[1].payload.distance, 199);
  assert.equal(vectors[2].expectedOutputs.outputs.methodology.verifiedWaterMl, 500);
  assert.equal(vectors[2].expectedOutputs.outputs.carbonReducedMgCO2e, '50000');
  assert.equal(vectors[3].inputs.items[1].payload.distance, 201);
  assert.equal(vectors[3].expectedOutputs.outputs.methodology.verifiedWaterMl, 500);
  assert.equal(vectors[3].expectedOutputs.verdict, 'VALID');
  assert.equal(vectors[4].inputs.items[0].model, 'RF-ST-FL-003');
  assert.equal(vectors[4].expectedOutputs.verdict, 'INVALID');
  assert.equal(vectors[5].expectedOutputs.verdict, 'INVALID');
  assert.equal(vectors[6].expectedOutputs.verdict, 'INVALID');
});
test('public v3 baseline reproduces the approved manifest and exact WASM bytes', async () => {
  const baseline = path.join(__dirname, '../packages/tumbler-2001-v3');
  const built = await buildPackage(dir, path.join(baseline, 'device-policy.json'));
  const approvedManifest = JSON.parse(await fs.readFile(path.join(baseline, 'manifest.json'), 'utf8'));
  const publication = JSON.parse(await fs.readFile(path.join(baseline, 'publication.json'), 'utf8'));
  assert.deepEqual(built.wasmBytes, await fs.readFile(path.join(baseline, 'methodology.wasm')));
  assert.equal(built.verification.methodologyHash, hashJson(approvedManifest));
  assert.equal(built.verification.methodologyHash, publication.methodologyHash);
});
test('rejects unbounded memory and terminates an infinite computation', async () => {
  const definition = JSON.parse(await fs.readFile(path.join(dir, 'definition.json'), 'utf8'));
  const policy = { testOnly: true };
  const vectors = [{ inputs: { waterIntakeMl: 850 }, expected: 20 }];
  const unbounded = await compile('(module (memory 1) (func (export "compute") (param i32) (result i32) i32.const 20))');
  await assert.rejects(verifyPackage({ manifest: { ...definition, wasmHash: ethers.utils.keccak256(unbounded),
    devicePolicyHash: hashJson(policy) }, wasmBytes: unbounded, policy, vectors }), /maximum required/);
  const infinite = await compile('(module (func (export "compute") (param i32) (result i32) (loop $forever br $forever) i32.const 0))');
  await assert.rejects(verifyPackage({ manifest: { ...definition, wasmHash: ethers.utils.keccak256(infinite),
    devicePolicyHash: hashJson(policy) }, wasmBytes: infinite, policy, vectors }), /timed out/);
});

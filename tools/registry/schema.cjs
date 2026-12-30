// Validate the local draft-07 snapshot synchronously. No remote schema loader.
const { createHash } = require('node:crypto');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const Ajv = require('../../apps/desktop/node_modules/ajv');

const schema = readFileSync(join(__dirname, 'agent.schema.json'));
const digest = createHash('sha256').update(schema).digest('hex');
if (digest !== 'c8789ca6a9c5eac2308f9cda4f3fa53c5e08536d0d325a97f049df6d7ea64a8d') {
  throw new Error('ACP Registry schema changed. Review the source and update the pin.');
}
const validate = new Ajv({ format: 'full', strictKeywords: true }).compile(JSON.parse(schema));
if (!validate(JSON.parse(readFileSync(0, 'utf8')))) {
  for (const error of validate.errors) {
    console.error('Invalid Registry entry', error.schemaPath, error.message);
  }
  process.exitCode = 1;
}

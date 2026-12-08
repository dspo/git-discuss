#!/usr/bin/env node
'use strict';

const { main } = require('../lib/run');

main(process.argv.slice(2)).catch((err) => {
  console.error(`git-discuss: ${(err && err.stack) || err}`);
  process.exit(1);
});

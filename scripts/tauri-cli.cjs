// Invoke @tauri-apps/cli without host-exe argv pollution from MiMo runtime.
const path = require("node:path");
const { run, logError } = require(path.join(
  __dirname,
  "..",
  "node_modules",
  "@tauri-apps",
  "cli",
));

const args = process.argv.slice(2);
run(args, "tauri")
  .then((code) => {
    process.exit(typeof code === "number" ? code : 0);
  })
  .catch((err) => {
    logError(err?.message ?? String(err));
    process.exit(1);
  });

import js from "@eslint/js";
import svelte from "eslint-plugin-svelte";
import globals from "globals";
import tsParser from "@typescript-eslint/parser";
import tsPlugin from "@typescript-eslint/eslint-plugin";

export default [
  {
    ignores: [
      "dist/",
      "node_modules/",
      "target/",
      "wiki/",
      "internal-wiki/",
      "src-tauri/",
      "coverage/",
      "site/",
      "docs-offline/",
      // Embedded copy of the built offline docs (scripts/embed-help.sh output;
      // gitignored). Generated vendored mkdocs-theme JS, never source.
      "public/help/",
      ".venv-docs/",
    ],
  },
  js.configs.recommended,
  ...svelte.configs["flat/recommended"],
  {
    languageOptions: {
      ecmaVersion: 2022,
      sourceType: "module",
      globals: {
        ...globals.browser,
        ...globals.node,
      },
    },
  },
  {
    // Svelte components use `<script lang="ts">`; route their script blocks
    // through the TypeScript-aware parser so type annotations parse, and swap
    // to the TS-aware unused-vars rule (the core rule mis-flags parameter names
    // inside function type annotations). `.ts` modules remain type-checked by
    // svelte-check rather than linted.
    files: ["**/*.svelte"],
    languageOptions: {
      parserOptions: {
        parser: tsParser,
      },
    },
    plugins: { "@typescript-eslint": tsPlugin },
    rules: {
      "no-unused-vars": "off",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { args: "after-used", varsIgnorePattern: "^_", argsIgnorePattern: "^_" },
      ],
    },
  },
];

// P3-5：ESLint 平面配置（eslint 9）。TS 语法交给 tsc（npm run build），
// 这里只管代码质量规则；React hooks 依赖数组检查对 tick 过期等 effect 尤其重要。
import js from "@eslint/js";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";

export default tseslint.config(
  { ignores: ["dist/", "src-tauri/", "node_modules/"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    plugins: { "react-hooks": reactHooks },
    languageOptions: {
      globals: { ...globals.browser },
    },
    rules: {
      ...reactHooks.configs.recommended.rules,
      // 后端为权威定义，前端类型仅做展示与提交，空对象模式在此项目无实益
      "@typescript-eslint/no-empty-object-type": "off",
    },
  }
);

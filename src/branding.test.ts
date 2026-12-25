import { expect, test } from "vitest"
import tauri from "../src-tauri/tauri.conf.json"
import { PRODUCT_NAME } from "./branding"

// The bundle's name can't import the constant, so hold the two together.
test("the frontend and the bundle agree on the name", () => {
  expect(PRODUCT_NAME).toBe(tauri.productName)
})

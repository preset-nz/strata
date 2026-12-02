// The launch splash's page (app-kit): the app's icon on the register background, in Strata's
// primary (oklch(0.5 0.085 210), ux-kit's `--primary`) and a lighter step of it.
import { splashPage } from "@preset.nz/app-kit/splash"
import icon from "../src-tauri/icons/icon.png"

splashPage({ icon, ink: "#06707e", tint: "#87cbd7" })

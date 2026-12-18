import { h } from "vue";
import { Layout as Md3Layout } from "@vaam-apps/vitepress-md3";
import DsFigures from "./DsFigures.vue";

// The md3 layout, with the home page's figures after its feature cards.
export const Layout = () => h(Md3Layout, null, { "home-features-after": () => h(DsFigures) });

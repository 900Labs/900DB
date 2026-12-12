import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";

const target = document.getElementById("app");
if (!target) {
  throw new Error("900DB renderer: mount target #app not found");
}

const app = mount(App, { target });

export default app;

import { component$ } from "@builder.io/qwik";

const title = "@NAME@";

export const head = { title };

export default component$(() => (
  <main>
    <h1>{title}</h1>
    <p>This page is made with Qwik.</p>
  </main>
));

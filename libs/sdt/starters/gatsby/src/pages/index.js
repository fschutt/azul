import React from "react";

const title = "@NAME@";

export const Head = () => <title>{title}</title>;

export default function Home() {
  return (
    <main>
      <h1>{title}</h1>
      <p>This page is made with Gatsby.</p>
    </main>
  );
}

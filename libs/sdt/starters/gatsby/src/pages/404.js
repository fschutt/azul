import { Link } from "gatsby";
import React from "react";

export const Head = () => <title>Page not found</title>;

export default function NotFound() {
  return (
    <main>
      <h1>Page not found</h1>
      <p>
        <Link to="/">Start page</Link>
      </p>
    </main>
  );
}

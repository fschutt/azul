const title = "@NAME@";

export const meta = () => [{ title }];

export default function Home() {
  return (
    <main>
      <h1>{title}</h1>
      <p>This page is made with React Router.</p>
    </main>
  );
}

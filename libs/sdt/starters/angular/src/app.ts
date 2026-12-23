import { Component } from "@angular/core";

@Component({
  selector: "app-root",
  template: `
    <main>
      <h1>{{ title }}</h1>
      <p>This page is made with Angular.</p>
    </main>
  `,
})
export class App {
  title = "@NAME@";
}

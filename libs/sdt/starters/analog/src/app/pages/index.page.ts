import { Component } from "@angular/core";

@Component({
  template: `
    <main>
      <h1>{{ title }}</h1>
      <p>This page is made with Analog.</p>
    </main>
  `,
})
export default class IndexPage {
  title = "@NAME@";
}

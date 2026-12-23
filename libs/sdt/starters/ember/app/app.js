import Application from "ember-strict-application-resolver";
import Router from "./router.js";
import application from "./templates/application.gjs";

export default class App extends Application {
  modules = {
    "./router": { default: Router },
    "./templates/application": { default: application },
  };
}

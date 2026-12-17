// The build of the Scala guide (https://azul.rs/ui/guide): `sbt run` builds and starts the
// counter. The native library is a separate download, see the guide.
//
// `sbt assembly` needs the sbt-assembly plugin. sbt reads plugins from project/plugins.sbt only,
// so add this line there: addSbtPlugin("com.eed3si9n" % "sbt-assembly" % "2.3.0")
name := "hello-world"
version := "1.0.0"
scalaVersion := "2.13.14"

resolvers += "azul-rs" at "https://azul.rs/ui/maven"

libraryDependencies += "rs.azul" % "azul" % "0.2.0"

Compile / mainClass := Some("com.azul.HelloWorld")
Compile / unmanagedSources / includeFilter := "HelloWorld.scala"

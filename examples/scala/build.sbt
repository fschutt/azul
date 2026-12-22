// The build of the Scala guide (https://azul.rs/ui/guide): `sbt run` builds and starts the
// counter. The native library is a separate download, see the guide.
//
// `sbt assembly` makes one jar. Its plugin, sbt-assembly, is named in project/plugins.sbt.
name := "hello-world"
version := "1.0.0"
scalaVersion := "2.13.14"

resolvers += "azul-rs" at "https://azul.rs/ui/maven"

libraryDependencies += "rs.azul" % "azul" % "0.2.0"

Compile / mainClass := Some("com.azul.HelloWorld")
Compile / unmanagedSources / includeFilter := "HelloWorld.scala"

<script setup>
const title = "@NAME@";

useHead({ title, htmlAttrs: { lang: "en" } });
</script>

<template>
  <main>
    <h1>{{ title }}</h1>
    <p>This page is made with Nuxt.</p>
  </main>
</template>

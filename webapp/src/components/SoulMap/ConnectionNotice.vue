<template>
  <div class="connection-notice" role="status" aria-live="polite">
    <div v-if="connection.problem" :class="connection.problem">
      <span class="spinner" aria-hidden="true"></span>{{ $t("soulmap." + connection.problem) }}
    </div>
  </div>
</template>

<script>
import {connection} from "../../js/soulmap/connection";

export default {
  name: "ConnectionNotice",
  data() {
    return {connection};
  }
}
</script>

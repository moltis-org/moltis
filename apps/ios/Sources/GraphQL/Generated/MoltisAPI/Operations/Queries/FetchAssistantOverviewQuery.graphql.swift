// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct FetchAssistantOverviewQuery: GraphQLQuery {
    static let operationName: String = "FetchAssistantOverview"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"query FetchAssistantOverview { agents { __typename identity { __typename name emoji theme } } usage { __typename status { __typename totalInputTokens totalOutputTokens sessionCount } cost { __typename cost } } memory { __typename status { __typename enabled fileCount chunkCount backend } } heartbeat { __typename status { __typename config { __typename enabled every model prompt deliver channel } promptSource hasPrompt } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.QueryRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("agents", Agents.self),
        .field("usage", Usage.self),
        .field("memory", Memory.self),
        .field("heartbeat", Heartbeat.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        FetchAssistantOverviewQuery.Data.self
      ] }

      /// Agent queries.
      var agents: Agents { __data["agents"] }
      /// Usage and cost queries.
      var usage: Usage { __data["usage"] }
      /// Memory system queries.
      var memory: Memory { __data["memory"] }
      /// Heartbeat queries.
      var heartbeat: Heartbeat { __data["heartbeat"] }

      /// Agents
      ///
      /// Parent Type: `AgentQuery`
      nonisolated struct Agents: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.AgentQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("identity", Identity.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchAssistantOverviewQuery.Data.Agents.self
        ] }

        /// Get agent identity.
        var identity: Identity { __data["identity"] }

        /// Agents.Identity
        ///
        /// Parent Type: `AgentIdentity`
        nonisolated struct Identity: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.AgentIdentity }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("name", String?.self),
            .field("emoji", String?.self),
            .field("theme", String?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchAssistantOverviewQuery.Data.Agents.Identity.self
          ] }

          var name: String? { __data["name"] }
          var emoji: String? { __data["emoji"] }
          var theme: String? { __data["theme"] }
        }
      }

      /// Usage
      ///
      /// Parent Type: `UsageQuery`
      nonisolated struct Usage: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.UsageQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("status", Status.self),
          .field("cost", Cost.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchAssistantOverviewQuery.Data.Usage.self
        ] }

        /// Get usage statistics.
        var status: Status { __data["status"] }
        /// Calculate cost for a usage period.
        var cost: Cost { __data["cost"] }

        /// Usage.Status
        ///
        /// Parent Type: `UsageStatus`
        nonisolated struct Status: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.UsageStatus }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("totalInputTokens", Int?.self),
            .field("totalOutputTokens", Int?.self),
            .field("sessionCount", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchAssistantOverviewQuery.Data.Usage.Status.self
          ] }

          var totalInputTokens: Int? { __data["totalInputTokens"] }
          var totalOutputTokens: Int? { __data["totalOutputTokens"] }
          var sessionCount: Int? { __data["sessionCount"] }
        }

        /// Usage.Cost
        ///
        /// Parent Type: `UsageCost`
        nonisolated struct Cost: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.UsageCost }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("cost", Double?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchAssistantOverviewQuery.Data.Usage.Cost.self
          ] }

          var cost: Double? { __data["cost"] }
        }
      }

      /// Memory
      ///
      /// Parent Type: `MemoryQuery`
      nonisolated struct Memory: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MemoryQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("status", Status.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchAssistantOverviewQuery.Data.Memory.self
        ] }

        /// Get memory system status.
        var status: Status { __data["status"] }

        /// Memory.Status
        ///
        /// Parent Type: `MemoryStatus`
        nonisolated struct Status: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MemoryStatus }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("enabled", Bool?.self),
            .field("fileCount", Int?.self),
            .field("chunkCount", Int?.self),
            .field("backend", String?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchAssistantOverviewQuery.Data.Memory.Status.self
          ] }

          var enabled: Bool? { __data["enabled"] }
          var fileCount: Int? { __data["fileCount"] }
          var chunkCount: Int? { __data["chunkCount"] }
          var backend: String? { __data["backend"] }
        }
      }

      /// Heartbeat
      ///
      /// Parent Type: `HeartbeatQuery`
      nonisolated struct Heartbeat: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.HeartbeatQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("status", Status.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchAssistantOverviewQuery.Data.Heartbeat.self
        ] }

        /// Get heartbeat configuration and status.
        var status: Status { __data["status"] }

        /// Heartbeat.Status
        ///
        /// Parent Type: `HeartbeatStatus`
        nonisolated struct Status: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.HeartbeatStatus }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("config", Config?.self),
            .field("promptSource", String?.self),
            .field("hasPrompt", Bool?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchAssistantOverviewQuery.Data.Heartbeat.Status.self
          ] }

          var config: Config? { __data["config"] }
          var promptSource: String? { __data["promptSource"] }
          var hasPrompt: Bool? { __data["hasPrompt"] }

          /// Heartbeat.Status.Config
          ///
          /// Parent Type: `HeartbeatConfig`
          nonisolated struct Config: MoltisAPI.SelectionSet {
            let __data: DataDict
            init(_dataDict: DataDict) { __data = _dataDict }

            static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.HeartbeatConfig }
            static var __selections: [ApolloAPI.Selection] { [
              .field("__typename", String.self),
              .field("enabled", Bool?.self),
              .field("every", String?.self),
              .field("model", String?.self),
              .field("prompt", String?.self),
              .field("deliver", Bool?.self),
              .field("channel", String?.self),
            ] }
            static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
              FetchAssistantOverviewQuery.Data.Heartbeat.Status.Config.self
            ] }

            var enabled: Bool? { __data["enabled"] }
            var every: String? { __data["every"] }
            var model: String? { __data["model"] }
            var prompt: String? { __data["prompt"] }
            var deliver: Bool? { __data["deliver"] }
            var channel: String? { __data["channel"] }
          }
        }
      }
    }
  }

}